use super::*;

impl<F: FnMut() -> String> Planner<'_, F> {
    /// O(pattern lookup + argument bytes) to emit one reversible note command.
    pub(super) fn note_statement(
        &mut self,
        pattern: &Expr<'_>,
        op: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Result<(), LowerError> {
        let (reference, quoted) = plugin_name(pattern)?;
        let pattern_id = if self.model.patterns.contains_key(reference) {
            reference
        } else {
            let mut names = self.model.patterns.iter().filter(|(_, pattern)| {
                if quoted {
                    pattern.name == reference
                } else {
                    pattern.name.eq_ignore_ascii_case(reference)
                }
            });
            let (id, _) = names
                .next()
                .ok_or_else(|| at(pattern.span, "unknown pattern"))?;
            if names.next().is_some() {
                return Err(at(pattern.span, "ambiguous pattern"));
            }
            id
        };
        if args.iter().any(|entry| entry.name.is_some()) {
            return Err(at(span, "expected positional note edit arguments"));
        }
        let args: Vec<_> = args.iter().map(|entry| &entry.value).collect();
        let mut payload = json!({"patternId":pattern_id});
        let route = match (op, args.as_slice()) {
            ("add", [id, start, length, pitch, velocity]) => {
                payload["notes"] = json!([{"noteId":plugin_name(id)?.0,"startTick":whole(start)?,
                    "lengthTicks":whole(length)?,"pitch":whole(pitch)?,"velocity":whole(velocity)?}]);
                "note.add"
            }
            ("move", [ids, ticks, pitch]) => {
                payload["noteIds"] = json!(note_ids(ids)?);
                payload["tickDelta"] = whole(ticks)?.into();
                payload["pitchDelta"] = whole(pitch)?.into();
                "note.move"
            }
            ("quantize", [ids, grid, strength] | [ids, grid, strength, _]) => {
                payload["noteIds"] = json!(note_ids(ids)?);
                payload["gridTicks"] = whole(grid)?.into();
                payload["strength"] = whole(strength)?.into();
                if let Some(mode) = args.get(3) {
                    payload["mode"] = plugin_name(mode)?.0.into();
                }
                "note.quantize"
            }
            ("transpose", [ids, pitch]) => {
                payload["noteIds"] = json!(note_ids(ids)?);
                payload["semitones"] = whole(pitch)?.into();
                "note.transpose"
            }
            _ => {
                return Err(at(
                    span,
                    "expected add, move, quantize or transpose with its note arguments",
                ));
            }
        };
        self.emit(span, route, payload)
    }
}

fn whole(expr: &Expr<'_>) -> Result<i32, LowerError> {
    let value = number(expr, None)?;
    if value.fract() == 0.0 && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value) {
        Ok(value as i32)
    } else {
        Err(at(expr.span, "expected a whole note edit value"))
    }
}

fn note_ids<'a>(expr: &'a Expr<'_>) -> Result<Vec<&'a str>, LowerError> {
    if let ExprKind::List(items) = &expr.kind {
        items
            .iter()
            .map(|value| plugin_name(value).map(|(id, _)| id))
            .collect()
    } else {
        Ok(vec![plugin_name(expr)?.0])
    }
}
