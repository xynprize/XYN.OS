use super::*;

impl<F: FnMut() -> String> Planner<'_, F> {
    /// O(log tracks) to stage a bus, making it visible to later statements.
    pub(super) fn create_bus(&mut self, name: &Expr<'_>, span: Span) -> Result<String, LowerError> {
        let name = text(name)?;
        let id = self.fresh(span)?;
        self.emit(span, "bus.create", json!({"trackId":id,"name":name}))?;
        self.model.tracks.insert(
            id.clone(),
            Track {
                kind: Some("bus".into()),
                name: name.into(),
                effects: BTreeMap::new(),
                effect_chain: Vec::new(),
            },
        );
        Ok(id)
    }

    pub(super) fn send_to(
        &mut self,
        track: &str,
        target: &Expr<'_>,
        gain: f64,
        tap: &str,
        span: Span,
    ) -> Result<(), LowerError> {
        let bus = self.track_matching(target, true)?;
        if self.model.tracks[&bus].kind.as_deref() != Some("bus") {
            return Err(at(target.span, "send target must be a bus"));
        }
        let id = self.fresh(span)?;
        self.emit(
            span,
            "send.add",
            json!({"sendId":id,"sourceTrackId":track,"targetBusId":bus,"gainDb":gain,"tap":tap}),
        )
    }

    pub(super) fn track_action(
        &mut self,
        name: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Result<String, LowerError> {
        match name {
            "create" => self.create_track(args, span),
            "reorder" => {
                let mut order = Vec::new();
                for arg in args {
                    if arg.name.is_some() {
                        return Err(at(arg.span, "expected a positional track reference"));
                    }
                    order.push(self.track(&arg.value)?);
                }
                self.emit(span, "track.reorder", json!({"trackIds":order}))?;
                Ok("track.reorder".into())
            }
            "setInput" => {
                let (id, input) = if args.len() == 2 {
                    let [track, clear] = positional(args, span)?;
                    if !matches!(clear.kind, ExprKind::Identifier("null")) {
                        return Err(at(clear.span, "expected null or two hardware channels"));
                    }
                    (self.track(track)?, Value::Null)
                } else {
                    let [track, left, right] = positional(args, span)?;
                    let channel = |expr: &Expr<'_>| {
                        u16::try_from(unsigned(expr)?).map_err(|_| {
                            at(expr.span, "hardware channel must be between 0 and 65535")
                        })
                    };
                    (
                        self.track(track)?,
                        json!({"kind":"hardware","channels":[channel(left)?,channel(right)?]}),
                    )
                };
                self.emit(span, "track.setInput", json!({"trackId":id,"input":input}))?;
                Ok(id)
            }
            _ => Err(at(span, "unsupported track action")),
        }
    }

    /// O(track options + log tracks) to make the created track visible in the script.
    fn create_track(&mut self, args: &[Argument<'_>], span: Span) -> Result<String, LowerError> {
        let Some((label, options)) = args.split_first() else {
            return Err(at(span, "track.create requires a track name"));
        };
        if label.name.is_some() {
            return Err(at(label.span, "expected a positional track name"));
        }
        let label = text(&label.value)?;
        let id = self.fresh(span)?;
        let mut data = json!({"trackId":id,"name":label});
        for option in options {
            let (key, value) = match option.name {
                Some("kind") => ("kind", json!(text(&option.value)?)),
                Some("colour") if matches!(option.value.kind, ExprKind::Identifier("null")) => {
                    ("colour", Value::Null)
                }
                Some("colour") => ("colour", json!(text(&option.value)?)),
                Some("displayOrder") => {
                    let number = number(&option.value, None)?;
                    if number.fract() != 0.0
                        || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&number)
                    {
                        return Err(at(
                            option.span,
                            "displayOrder must be a signed 32-bit integer",
                        ));
                    }
                    ("displayOrder", json!(number as i32))
                }
                _ => return Err(at(option.span, "expected kind, colour or displayOrder")),
            };
            if data.get(key).is_some() {
                return Err(at(option.span, "duplicate track creation field"));
            }
            data[key] = value;
        }
        let kind = data["kind"].as_str().unwrap_or("audio").to_owned();
        self.emit(span, "track.create", data)?;
        self.model.tracks.insert(
            id.clone(),
            Track {
                kind: Some(kind),
                name: label.into(),
                effects: BTreeMap::new(),
                effect_chain: Vec::new(),
            },
        );
        Ok(id)
    }

    /// Lower a bounded timeline command using the same editable API as the CLI.
    pub(super) fn timeline_action(
        &mut self,
        object: &Expr<'_>,
        name: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Option<Result<String, LowerError>> {
        let action = match object.kind {
            ExprKind::Identifier("loop") => match name {
                "set" => "loop.set",
                "clear" => "loop.clear",
                _ => return None,
            },
            ExprKind::Identifier("marker") => match name {
                "add" => "marker.add",
                "move" => "marker.move",
                "rename" => "marker.rename",
                "remove" => "marker.remove",
                _ => return None,
            },
            ExprKind::Identifier("tempoMap") if name == "setMeter" => "tempoMap.setMeter",
            ExprKind::Identifier("clip") => match name {
                "move" => "clip.move",
                "resize" => "clip.resize",
                "remove" => "clip.remove",
                _ => return None,
            },
            ExprKind::Identifier("audioClip") if name == "move" => "audioClip.move",
            ExprKind::Identifier("instrument") if name == "setSample" => "instrument.setSample",
            _ if name == "placeInMeter" => "clip.place",
            _ => return None,
        };
        Some((|| {
            let payload = match action {
                "loop.set" => {
                    let [start, end, enabled] = positional(args, span)?;
                    // The parser reads bare true/false as Boolean literals;
                    // identifiers and quoted strings keep working.
                    let enabled = match &enabled.kind {
                        ExprKind::Literal(Literal::Bool(enabled)) => *enabled,
                        _ => match text(enabled)? {
                            "true" => true,
                            "false" => false,
                            _ => return Err(at(enabled.span, "expected true or false")),
                        },
                    };
                    json!({"startTick":unsigned(start)?, "endTick":unsigned(end)?, "enabled":enabled})
                }
                "loop.clear" => {
                    let [] = positional(args, span)?;
                    json!({})
                }
                "marker.add" => {
                    let [id, tick, name] = positional(args, span)?;
                    json!({"markerId":text(id)?, "tick":unsigned(tick)?, "name":text(name)?})
                }
                "marker.move" => {
                    let [id, tick] = positional(args, span)?;
                    json!({"markerId":text(id)?, "tick":unsigned(tick)?})
                }
                "marker.rename" => {
                    let [id, name] = positional(args, span)?;
                    json!({"markerId":text(id)?, "name":text(name)?})
                }
                "marker.remove" => json!({"markerId":text(one_arg(args, span)?)?}),
                "clip.move" | "audioClip.move" => {
                    let (id, start, track) = if args.len() == 3 {
                        let [id, start, track] = positional(args, span)?;
                        (id, start, Some(self.track(track)?))
                    } else {
                        let [id, start] = positional(args, span)?;
                        (id, start, None)
                    };
                    let mut payload = json!({"clipId":text(id)?,"trackId":track});
                    if action == "clip.move" {
                        payload["startTick"] = unsigned(start)?.into();
                    } else {
                        payload["startSample"] = sample(start)?.into();
                    }
                    payload
                }
                "clip.resize" => {
                    let Some((id, changes)) = args.split_first() else {
                        return Err(at(
                            span,
                            "clip.resize requires a clip ID and named trim fields",
                        ));
                    };
                    if id.name.is_some() || changes.is_empty() {
                        return Err(at(
                            span,
                            "clip.resize requires a clip ID and named trim fields",
                        ));
                    }
                    let mut payload = json!({"clipId":text(&id.value)?});
                    for change in changes {
                        let (key, value) = match change.name {
                            Some("offsetTicks") => ("offsetTicks", json!(unsigned(&change.value)?)),
                            Some("lengthTicks")
                                if matches!(change.value.kind, ExprKind::Identifier("null")) =>
                            {
                                ("lengthTicks", Value::Null)
                            }
                            Some("lengthTicks") => ("lengthTicks", json!(unsigned(&change.value)?)),
                            _ => {
                                return Err(at(change.span, "expected offsetTicks or lengthTicks"));
                            }
                        };
                        if payload.get(key).is_some() {
                            return Err(at(change.span, "duplicate trim field"));
                        }
                        payload[key] = value;
                    }
                    payload
                }
                "clip.remove" => json!({"clipId":text(one_arg(args, span)?)?}),
                "instrument.setSample" => {
                    let [track, asset] = positional(args, span)?;
                    json!({"trackId":self.track(track)?, "asset":text(asset)?})
                }
                "tempoMap.setMeter" => {
                    let [tick, numerator, denominator] = positional(args, span)?;
                    json!({"tick":unsigned(tick)?, "numerator":unsigned(numerator)?, "denominator":unsigned(denominator)?})
                }
                _ => {
                    let pattern = selector(object, "pattern")?;
                    let [track, bar] = positional(args, span)?;
                    json!({"clipId":self.fresh(span)?, "patternId":pattern, "trackId":self.track(track)?, "barInMeter":unsigned(bar)?})
                }
            };
            self.emit(span, action, payload)?;
            Ok(action.into())
        })())
    }

    /// O(asset registry + target resolution + argument count).
    pub(super) fn arrangement_call(
        &mut self,
        object: &Expr<'_>,
        name: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Result<String, LowerError> {
        match name {
            "send" => {
                let [target, gain, tap] = positional(args, span)?;
                let track = self.track(object)?;
                self.send_to(
                    &track,
                    target,
                    number(gain, Some(Unit::Decibels))?,
                    send_tap(tap)?,
                    span,
                )?;
                Ok(track)
            }
            "sendSet" | "sendRemove" => {
                let id = selector(object, "send")?;
                if name == "sendSet" {
                    let [gain, tap] = positional(args, span)?;
                    self.emit(span, "send.set", json!({"sendId":id,"gainDb":number(gain, Some(Unit::Decibels))?,"tap":send_tap(tap)?}))?;
                } else {
                    let [] = positional(args, span)?;
                    self.emit(span, "send.remove", json!({"sendId":id}))?;
                }
                Ok(id.into())
            }
            "place" => {
                let asset = selector(object, "sample")?;
                let mut matches = self.model.assets.iter().filter(|(hash, entry)| {
                    hash.as_str() == asset
                        || entry.path == asset
                        || entry.original_path.as_deref() == Some(asset)
                });
                let (hash, _) = matches
                    .next()
                    .ok_or_else(|| at(object.span, "unknown registered sample"))?;
                if matches.next().is_some() {
                    return Err(at(object.span, "ambiguous sample; select by hash"));
                }
                let hash = hash.clone();
                let [target, start, offset, length] = positional(args, span)?;
                let track = self.track(target)?;
                let id = self.fresh(span)?;
                self.emit(span, "audioClip.place", json!({"clipId":id,"trackId":track,"assetSha256":hash,
                    "startSample":sample(start)?,"offsetSamples":sample(offset)?,"lengthSamples":sample(length)?}))?;
                Ok(id)
            }
            "trim" | "split" | "fade" => self.edit_clip(object, name, args, span),
            _ => self.automation(object, name, args, span),
        }
    }

    fn edit_clip(
        &mut self,
        object: &Expr<'_>,
        name: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Result<String, LowerError> {
        let id = selector(object, "clip")?;
        match name {
            "trim" => {
                let [offset, length] = positional(args, span)?;
                self.emit(span,"audioClip.trim",json!({"clipId":id,"offsetSamples":sample(offset)?,"lengthSamples":sample(length)?}))?;
            }
            "split" => {
                let at_sample = sample(one_arg(args, span)?)?;
                let left = self.fresh(span)?;
                let right = self.fresh(span)?;
                self.emit(
                    span,
                    "audioClip.split",
                    json!({"clipId":id,"atSample":at_sample,"leftClipId":left,"rightClipId":right}),
                )?;
            }
            _ => {
                let [fade_in, fade_out, curve] = positional(args, span)?;
                let curve = match text(curve)? {
                    curve @ ("linear" | "equalPower") => curve,
                    _ => return Err(at(curve.span, "expected linear or equalPower")),
                };
                let fade = |expr| {
                    let length = sample(expr)?;
                    Ok::<_, LowerError>(
                        (length != 0).then(|| json!({"lengthSamples":length,"curve":curve})),
                    )
                };
                self.emit(
                    span,
                    "audioClip.fade",
                    json!({"clipId":id,"fadeIn":fade(fade_in)?,"fadeOut":fade(fade_out)?}),
                )?;
            }
        }
        Ok(id.into())
    }

    fn automation(
        &mut self,
        object: &Expr<'_>,
        name: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Result<String, LowerError> {
        let (track, target, rest) = if let ExprKind::Index {
            object: chain,
            index,
        } = &object.kind
            && matches!(chain.kind, ExprKind::Member { name: "fx", .. })
        {
            let track = self.track(fx_chain(chain)?)?;
            let instance = self.effect(&track, index)?;
            let Some((param, rest)) = args.split_first().filter(|(first, _)| first.name.is_none())
            else {
                return Err(at(span, "expected a plugin parameter"));
            };
            let target = json!({"kind":"pluginParameter","trackId":track,"instanceId":instance,"parameterId":text(&param.value)?});
            (track, target, rest)
        } else {
            let track = self.track(object)?;
            let target = json!({"kind":"trackGain","trackId":track});
            (track, target, args)
        };
        if name == "clearAutomation" {
            let [] = positional(rest, span)?;
            self.emit(span, "automation.clear", json!({"target":target}))?;
        } else {
            let [curve, points] = positional(rest, span)?;
            let curve = match text(curve)? {
                curve @ ("linear" | "step") => curve,
                _ => return Err(at(curve.span, "expected linear or step")),
            };
            let ExprKind::List(points) = &points.kind else {
                return Err(at(points.span, "expected a list of [tick, value] pairs"));
            };
            let points = points
                .iter()
                .map(|point| {
                    let ExprKind::List(pair) = &point.kind else {
                        return Err(at(point.span, "expected [tick, value]"));
                    };
                    let [tick, value] = pair.as_slice() else {
                        return Err(at(point.span, "expected [tick, value]"));
                    };
                    let tick = u32::try_from(integer(tick, None)?)
                        .map_err(|_| at(tick.span, "tick out of range"))?;
                    let value = match number(value, None) {
                        Ok(n) => json!(n),
                        Err(_) => match &value.kind {
                            ExprKind::Literal(Literal::String(value)) => json!(value),
                            _ => json!(display_value(value)?),
                        },
                    };
                    Ok(json!({"tick":tick,"value":value}))
                })
                .collect::<Result<Vec<_>, LowerError>>()?;
            self.emit(
                span,
                "automation.setPoints",
                json!({"target":target,"curve":curve,"points":points}),
            )?;
        }
        Ok(track)
    }
}

fn positional<'a, 'b, const N: usize>(
    args: &'b [Argument<'a>],
    span: Span,
) -> Result<[&'b Expr<'a>; N], LowerError> {
    let args: &[Argument<'a>; N] = args
        .try_into()
        .map_err(|_| at(span, "wrong number of positional arguments"))?;
    if args.iter().any(|arg| arg.name.is_some()) {
        return Err(at(span, "expected positional arguments"));
    }
    Ok(std::array::from_fn(|i| &args[i].value))
}

fn text<'a>(expr: &'a Expr<'_>) -> Result<&'a str, LowerError> {
    plugin_name(expr).map(|(name, _)| name)
}

fn selector<'a>(expr: &'a Expr<'_>, expected: &str) -> Result<&'a str, LowerError> {
    if let ExprKind::Call { callee, args } = &expr.kind
        && matches!(callee.kind, ExprKind::Identifier(name) if name == expected)
    {
        return text(one_arg(args, expr.span)?);
    }
    Err(at(expr.span, "expected a sample, clip or send selector"))
}

fn send_tap<'a>(expr: &'a Expr<'_>) -> Result<&'a str, LowerError> {
    match text(expr)? {
        tap @ ("preFader" | "postFader") => Ok(tap),
        _ => Err(at(expr.span, "expected preFader or postFader")),
    }
}

fn sample(expr: &Expr<'_>) -> Result<u64, LowerError> {
    integer(expr, Some(Unit::Samples))
}

fn integer(expr: &Expr<'_>, unit: Option<Unit>) -> Result<u64, LowerError> {
    let n = number(expr, unit)?;
    if (0.0..=9_007_199_254_740_991.0).contains(&n) && n.fract() == 0.0 {
        Ok(n as u64)
    } else {
        Err(at(
            expr.span,
            "expected an exactly representable nonnegative integer",
        ))
    }
}

fn unsigned(expr: &Expr<'_>) -> Result<u32, LowerError> {
    let value = number(expr, None)?;
    if !(0.0..=f64::from(u32::MAX)).contains(&value) || value.fract() != 0.0 {
        return Err(at(expr.span, "expected an unsigned whole number"));
    }
    Ok(value as u32)
}
