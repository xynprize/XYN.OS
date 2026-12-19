mod arrangement;
mod notes;

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use xyn_protocol::{
    InputPort, MAX_TRANSACTION_COMMANDS, OutputPort, PluginManifest, PluginRole, Request, Response,
    RouteConnect, Status, Tempo, TransactionCommand, tool_request,
};

use crate::{
    Argument, AssignOp, Expr, ExprKind, Literal, ParseError, Span, Statement, StatementKind,
    UnaryOp, Unit, parse,
};

/// Host-resolved channel slots and plugin names. Plugins are registry descriptors;
/// a script cannot introduce a new descriptor by supplying a filesystem path.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Bindings {
    pub channels: BTreeMap<u16, String>,
    pub plugins: BTreeMap<String, PluginBinding>,
    /// A plugin alias or descriptor ID from `plugins`.
    pub default_compressor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginBinding {
    pub plugin_id: String,
    pub manifest: Option<PluginManifest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowerError {
    pub span: Span,
    pub message: &'static str,
}

impl std::fmt::Display for LowerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} at bytes {}–{}",
            self.message, self.span.start, self.span.end
        )
    }
}
impl std::error::Error for LowerError {}
impl From<ParseError> for LowerError {
    fn from(error: ParseError) -> Self {
        Self {
            span: error.span,
            message: error.message,
        }
    }
}

/// O(route argument bytes). Standalone native calls share protocol validation.
fn native_call(
    statement: &Statement<'_>,
    id: &str,
    revision: u64,
) -> Result<Option<Request>, LowerError> {
    let StatementKind::Expr(Expr {
        kind: ExprKind::Call { callee, args },
        ..
    }) = &statement.kind
    else {
        return Ok(None);
    };
    if callee.kind != ExprKind::Identifier("call") {
        return Ok(None);
    }
    let fail = |message| at(statement.span, message);
    let [route, payload] = args.as_slice() else {
        return Err(fail("call requires a route and a JSON object string"));
    };
    let (ExprKind::Literal(Literal::String(route)), ExprKind::Literal(Literal::String(payload))) =
        (&route.value.kind, &payload.value.kind)
    else {
        return Err(fail("call arguments must be strings"));
    };
    if xyn_protocol::required_capability(route).is_none() {
        return Err(fail("unknown native route"));
    }
    xyn_protocol::check_json_limits(payload.as_bytes())
        .map_err(|_| fail("native JSON exceeds its limits"))?;
    let mut value: Value =
        serde_json::from_str(payload).map_err(|_| fail("invalid native JSON"))?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| fail("native arguments must be an object"))?;
    let transaction = object
        .remove("transactionId")
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| fail("transactionId must be a string"))
        })
        .transpose()?;
    let mut request = tool_request(id.into(), route.clone(), value, Some(revision));
    request.transaction_id = transaction;
    xyn_protocol::Command::decode(&request)
        .map_err(|_| fail("invalid arguments for native route"))?;
    Ok(Some(request))
}

/// Plan a revision-checked request from a snapshot without dispatching it.
/// The planner works in O(source parsing + snapshot size + per-edit lookup and clone costs).
/// It checks a 250 ms cooperative deadline and limits statements and edits to 32.
/// The host supplies fresh UUIDs. It must not reuse an ID across planned edits.
pub fn lower(
    source: &str,
    snapshot: &Response,
    bindings: &Bindings,
    request_id: String,
    ids: impl FnMut() -> String,
) -> Result<Request, LowerError> {
    let deadline = Instant::now() + Duration::from_millis(250);
    let program = parse(source)?;
    let fail = |message| at(program.span, message);
    if program.statements.len() > MAX_TRANSACTION_COMMANDS {
        return Err(fail("script exceeds the statement limit"));
    }
    if let [statement] = program.statements.as_slice()
        && let Some(request) = native_call(statement, &request_id, snapshot.revision)?
    {
        return Ok(request);
    }
    let Some(value) = snapshot
        .result
        .as_ref()
        .filter(|_| snapshot.status == Status::Applied)
    else {
        return Err(fail("expected an applied project snapshot"));
    };
    let model = Snapshot::deserialize(value).map_err(|_| fail("invalid project snapshot"))?;
    if model.tracks.values().any(|track| {
        !track
            .effect_chain
            .iter()
            .all(|id| track.effects.contains_key(id))
    }) {
        return Err(fail("snapshot effect chain references an unknown instance"));
    }
    let used = model
        .tracks
        .keys()
        .chain(model.routes.keys())
        .chain(model.tracks.values().flat_map(|track| track.effects.keys()))
        .cloned()
        .collect();
    let mut planner = Planner {
        model,
        channels: bindings.channels.clone(),
        bindings,
        ids,
        used,
        aliases: BTreeMap::new(),
        edits: Vec::new(),
        deadline,
    };

    if program.statements.len() == 1
        && let Some(value) = tempo_value(&program.statements[0])
    {
        planner.check(value.span)?;
        let bpm =
            Tempo::try_from(number(value, None)?).map_err(|message| at(value.span, message))?;
        return Ok(tool_request(
            request_id,
            "transport.setTempo".into(),
            json!({"bpm":bpm}),
            Some(snapshot.revision),
        ));
    }

    if program.statements.len() == 1
        && let Some(marker) = marker_seek(&program.statements[0])
    {
        return Ok(tool_request(
            request_id,
            "transport.seek".into(),
            json!({"markerId":plugin_name(marker)?.0}),
            Some(snapshot.revision),
        ));
    }
    for statement in &program.statements {
        planner.check(statement.span)?;
        if marker_seek(statement).is_some() {
            return Err(at(statement.span, "marker seek must be submitted alone"));
        }
        if tempo_value(statement).is_some() {
            return Err(at(
                statement.span,
                "bpm must be submitted alone because transport is not transactional",
            ));
        }
        planner.statement(statement)?;
    }
    if planner.edits.is_empty() {
        return Err(fail("script contains no Control API edits"));
    }
    planner.check(program.span)?;
    let transaction_id = request_id.clone();
    let mut request = tool_request(
        request_id,
        "project.transaction".into(),
        json!({"commands":planner.edits}),
        Some(snapshot.revision),
    );
    request.transaction_id = Some(transaction_id);
    Ok(request)
}

#[derive(Debug, Deserialize)]
struct PatternName {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Snapshot {
    #[serde(default)]
    patterns: BTreeMap<String, PatternName>,
    tracks: BTreeMap<String, Track>,
    routes: BTreeMap<String, RouteConnect>,
    #[serde(default)]
    assets: BTreeMap<String, AssetPath>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetPath {
    path: String,
    original_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Track {
    #[serde(default)]
    kind: Option<String>,
    name: String,
    effects: BTreeMap<String, Effect>,
    effect_chain: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Effect {
    plugin_id: String,
}

struct Planner<'a, F> {
    model: Snapshot,
    channels: BTreeMap<u16, String>,
    bindings: &'a Bindings,
    ids: F,
    used: BTreeSet<String>,
    aliases: BTreeMap<String, String>,
    edits: Vec<TransactionCommand>,
    deadline: Instant,
}

impl<'a, F: FnMut() -> String> Planner<'a, F> {
    fn check(&self, span: Span) -> Result<(), LowerError> {
        if Instant::now() >= self.deadline {
            Err(at(span, "lowering time budget exceeded"))
        } else {
            Ok(())
        }
    }

    fn emit(&mut self, span: Span, command: &str, args: Value) -> Result<(), LowerError> {
        self.check(span)?;
        if self.edits.len() >= MAX_TRANSACTION_COMMANDS {
            return Err(at(span, "script exceeds the command limit"));
        }
        self.edits.push(TransactionCommand {
            command: command.into(),
            args,
        });
        Ok(())
    }

    fn fresh(&mut self, span: Span) -> Result<String, LowerError> {
        self.check(span)?;
        let id = (self.ids)();
        if !self.used.insert(id.clone()) {
            return Err(at(span, "ID provider returned a duplicate ID"));
        }
        Ok(id)
    }

    fn statement(&mut self, statement: &'a Statement<'a>) -> Result<(), LowerError> {
        match &statement.kind {
            StatementKind::Let { name, value } => {
                if matches!(*name, "master" | "mixer") || channel_slot(name, "channel").is_some() {
                    return Err(at(
                        statement.span,
                        "alias shadows a built-in track selector",
                    ));
                }
                let track = self.track(value)?;
                if self
                    .aliases
                    .insert(name.to_ascii_lowercase(), track)
                    .is_some()
                {
                    return Err(at(statement.span, "track alias is already bound"));
                }
                Ok(())
            }
            StatementKind::Assign {
                target,
                op: AssignOp::Set,
                value,
            } => {
                let ExprKind::Identifier(target) = target.kind else {
                    return Err(at(target.span, "expected a channel assignment"));
                };
                let slot = channel_slot(target, "channel")
                    .ok_or_else(|| at(statement.span, "expected a numbered channel assignment"))?;
                self.clone_track(slot, value, statement.span)
            }
            StatementKind::Notes {
                pattern,
                operation,
                args,
            } => self.note_statement(pattern, operation, args, statement.span),
            StatementKind::Expr(expr) => self.call(expr).map(|_| ()),
            StatementKind::Quick {
                command,
                receiver: Some(receiver),
                argument,
            } => {
                let slot = channel_slot(receiver, "ch")
                    .ok_or_else(|| at(statement.span, "invalid channel number"))?;
                let track = self.slot(slot, statement.span)?;
                match *command {
                    "vol" => self.emit(
                        statement.span,
                        "track.set",
                        json!({
                            "trackId": track, "gainDb": number(argument, Some(Unit::Decibels))?
                        }),
                    ),
                    "send" => self.send_to(&track, argument, 0.0, "postFader", statement.span),
                    "add" => self.add(&track, argument, None).map(|_| ()),
                    "rm" => {
                        let instance = self.effect(&track, argument)?;
                        self.remove(&track, &instance, statement.span)
                    }
                    _ => Err(at(statement.span, "unsupported quick command")),
                }
            }
            StatementKind::Quick {
                command: "bus",
                receiver: None,
                argument,
            } => self.create_bus(argument, statement.span).map(|_| ()),
            _ => Err(at(statement.span, "unsupported script statement")),
        }
    }

    fn slot(&self, slot: u16, span: Span) -> Result<String, LowerError> {
        self.channels
            .get(&slot)
            .filter(|id| self.model.tracks.contains_key(*id))
            .cloned()
            .ok_or_else(|| at(span, "channel slot is not bound to a track"))
    }

    /// Resolve a snapshot label in O(number of tracks).
    fn named_track(
        &self,
        name: &str,
        span: Span,
        exact: bool,
        bus_only: bool,
    ) -> Result<String, LowerError> {
        let mut matches = self.model.tracks.iter().filter(|(_, track)| {
            let kind = track.kind.as_deref();
            if kind == Some("master") || (bus_only && kind != Some("bus")) {
                false
            } else if exact {
                track.name == name
            } else {
                track.name.eq_ignore_ascii_case(name)
            }
        });
        let (id, _) = matches
            .next()
            .ok_or_else(|| at(span, "unknown track name"))?;
        if matches.next().is_some() {
            return Err(at(span, "ambiguous track name"));
        }
        Ok(id.clone())
    }

    /// Normalize identifier aliases in O(identifier bytes), then look them up in
    /// O(log aliases) comparisons before scanning track labels.
    fn track(&mut self, expr: &Expr<'_>) -> Result<String, LowerError> {
        self.track_matching(expr, false)
    }

    fn track_matching(&mut self, expr: &Expr<'_>, bus_only: bool) -> Result<String, LowerError> {
        match &expr.kind {
            ExprKind::Identifier("master") => self
                .model
                .tracks
                .iter()
                .find(|(_, track)| track.kind.as_deref() == Some("master"))
                .map(|(id, _)| id.clone())
                .ok_or_else(|| at(expr.span, "snapshot has no master")),
            ExprKind::Identifier(name) => {
                if let Some(slot) = channel_slot(name, "channel") {
                    return self.slot(slot, expr.span);
                }
                if let Some(track) = self.aliases.get(&name.to_ascii_lowercase()) {
                    return Ok(track.clone());
                }
                self.named_track(name, expr.span, false, bus_only)
            }
            ExprKind::Literal(Literal::String(name)) => {
                if let Some((id, _)) = self.model.tracks.get_key_value(name) {
                    return Ok(id.clone());
                }
                self.named_track(name, expr.span, true, bus_only)
            }
            ExprKind::Index { object, index }
                if matches!(object.kind, ExprKind::Identifier("mixer")) =>
            {
                self.slot(slot_number(index)?, expr.span)
            }
            ExprKind::Group(inner) => self.track_matching(inner, bus_only),
            ExprKind::Call { callee, .. }
                if matches!(
                    callee.kind,
                    ExprKind::Member { name: "insert", .. } | ExprKind::Identifier("bus")
                ) || matches!(
                    &callee.kind,
                    ExprKind::Member { object, name: "create" }
                        if matches!(object.kind, ExprKind::Identifier("track"))
                ) =>
            {
                self.call(expr)
            }
            _ => Err(at(expr.span, "expected a track reference")),
        }
    }

    fn call(&mut self, expr: &Expr<'_>) -> Result<String, LowerError> {
        let ExprKind::Call { callee, args } = &expr.kind else {
            return Err(at(expr.span, "expected a supported Control API call"));
        };
        if matches!(callee.kind, ExprKind::Identifier("bus")) {
            return self.create_bus(one_arg(args, expr.span)?, expr.span);
        }
        let ExprKind::Member { object, name } = &callee.kind else {
            return Err(at(callee.span, "unsupported function"));
        };
        if matches!(object.kind, ExprKind::Identifier("track"))
            && matches!(*name, "create" | "reorder" | "setInput")
        {
            return self.track_action(name, args, expr.span);
        }
        if let Some(result) = self.timeline_action(object, name, args, expr.span) {
            return result;
        }
        match *name {
            "send" | "sendSet" | "sendRemove" | "place" | "trim" | "split" | "fade"
            | "automate" | "clearAutomation" => {
                self.arrangement_call(object, name, args, expr.span)
            }
            "insert" | "add" => {
                let receiver = if *name == "insert" {
                    object
                } else {
                    fx_chain(object)?
                };
                let track = self.track(receiver)?;
                self.add(&track, one_arg(args, expr.span)?, None)?;
                Ok(track)
            }
            "remove" => {
                let track = self.track(fx_chain(object)?)?;
                let instance = self.effect(&track, one_arg(args, expr.span)?)?;
                self.remove(&track, &instance, expr.span)?;
                Ok(track)
            }
            "replace" => {
                let (chain, index, plugin) = match &object.kind {
                    ExprKind::Index {
                        object: chain,
                        index,
                    } => (chain.as_ref(), index.as_ref(), one_arg(args, expr.span)?),
                    _ => match args.as_slice() {
                        [slot, plugin] if slot.name.is_none() && plugin.name.is_none() => {
                            (object.as_ref(), &slot.value, &plugin.value)
                        }
                        _ => {
                            return Err(at(
                                expr.span,
                                "replace requires an effect slot and descriptor",
                            ));
                        }
                    },
                };
                let track = self.track(fx_chain(chain)?)?;
                let slot = slot_number(index)? - 1;
                let instance = self.model.tracks[&track]
                    .effect_chain
                    .get(usize::from(slot))
                    .cloned()
                    .ok_or_else(|| at(index.span, "effect slot does not exist"))?;
                self.remove(&track, &instance, expr.span)?;
                self.add(&track, plugin, Some(slot))?;
                Ok(track)
            }
            "route" => {
                let from = self.track(object)?;
                let to = self.track(one_arg(args, expr.span)?)?;
                let route_id = self.fresh(expr.span)?;
                let route = RouteConnect {
                    route_id: route_id.clone(),
                    source: OutputPort::Track {
                        track_id: from.clone(),
                        channel: 0,
                    },
                    destination: InputPort::Track {
                        track_id: to,
                        channel: 0,
                    },
                };
                self.emit(expr.span, "route.connect", json!(route))?;
                self.model.routes.insert(route_id, route);
                Ok(from)
            }
            "compress" => {
                let track = self.track(object)?;
                self.compress(&track, args, expr.span)?;
                Ok(track)
            }
            _ => Err(at(expr.span, "unsupported Control API method")),
        }
    }

    fn descriptor(
        &self,
        name: &str,
        exact: bool,
        span: Span,
    ) -> Result<&PluginBinding, LowerError> {
        let mut found: Option<&PluginBinding> = None;
        for (alias, plugin) in &self.bindings.plugins {
            let display = plugin
                .manifest
                .as_ref()
                .map(|manifest| manifest.display_name.as_str());
            let matched = if exact {
                name == plugin.plugin_id || display == Some(name)
            } else {
                alias.eq_ignore_ascii_case(name)
            };
            if matched {
                if found.is_some_and(|old| old.plugin_id != plugin.plugin_id) {
                    return Err(at(span, "ambiguous plugin descriptor"));
                }
                found = Some(plugin);
            }
        }
        found.ok_or_else(|| at(span, "unknown plugin descriptor"))
    }

    fn add(
        &mut self,
        track: &str,
        selector: &Expr<'_>,
        slot: Option<u16>,
    ) -> Result<String, LowerError> {
        let (name, exact) = plugin_name(selector)?;
        let plugin = self
            .descriptor(name, exact, selector.span)?
            .plugin_id
            .clone();
        self.add_descriptor(track, plugin, slot, selector.span)
    }

    fn add_descriptor(
        &mut self,
        track: &str,
        plugin: String,
        slot: Option<u16>,
        span: Span,
    ) -> Result<String, LowerError> {
        let instance = self.fresh(span)?;
        self.emit(
            span,
            "fx.add",
            json!({"trackId":track,"instanceId":instance,"pluginId":plugin,"slot":slot}),
        )?;
        let model = self.model.tracks.get_mut(track).expect("validated track");
        let position = slot.map_or(model.effect_chain.len(), usize::from);
        model.effect_chain.insert(position, instance.clone());
        model
            .effects
            .insert(instance.clone(), Effect { plugin_id: plugin });
        Ok(instance)
    }

    fn matching_effects(
        &self,
        track: &str,
        selector: &Expr<'_>,
    ) -> Result<Vec<String>, LowerError> {
        let model = &self.model.tracks[track];
        if matches!(selector.kind, ExprKind::Literal(Literal::Number(_))) {
            let slot = usize::from(slot_number(selector)? - 1);
            let id = model
                .effect_chain
                .get(slot)
                .ok_or_else(|| at(selector.span, "effect slot does not exist"))?;
            return Ok(vec![id.clone()]);
        }
        let (name, exact) = plugin_name(selector)?;
        if exact && model.effects.contains_key(name) {
            return Ok(vec![name.into()]);
        }
        let plugin = &self.descriptor(name, exact, selector.span)?.plugin_id;
        Ok(model
            .effect_chain
            .iter()
            .filter(|id| &model.effects[*id].plugin_id == plugin)
            .cloned()
            .collect())
    }

    fn effect(&self, track: &str, selector: &Expr<'_>) -> Result<String, LowerError> {
        let matches = self.matching_effects(track, selector)?;
        match matches.as_slice() {
            [id] => Ok(id.clone()),
            [] => Err(at(selector.span, "effect not found")),
            _ => Err(at(
                selector.span,
                "ambiguous effect; select a slot or instance ID",
            )),
        }
    }

    fn remove(&mut self, track: &str, instance: &str, span: Span) -> Result<(), LowerError> {
        self.emit(
            span,
            "fx.remove",
            json!({"trackId":track,"instanceId":instance}),
        )?;
        let model = self.model.tracks.get_mut(track).expect("validated track");
        model.effect_chain.retain(|id| id != instance);
        model.effects.remove(instance);
        Ok(())
    }

    fn compress(
        &mut self,
        track: &str,
        args: &[Argument<'_>],
        span: Span,
    ) -> Result<(), LowerError> {
        let is_compressor = |plugin: &PluginBinding| {
            plugin.manifest.as_ref().is_some_and(|manifest| {
                manifest.plugin_id == plugin.plugin_id && manifest.role == PluginRole::Compressor
            })
        };
        let model = &self.model.tracks[track];
        let mut compressors = model.effect_chain.iter().filter(|id| {
            self.bindings.plugins.values().any(|plugin| {
                plugin.plugin_id == model.effects[*id].plugin_id && is_compressor(plugin)
            })
        });
        let existing = compressors.next().cloned();
        if compressors.next().is_some() {
            return Err(at(span, "ambiguous compressor; select an instance"));
        }
        let instance = if let Some(instance) = existing {
            instance
        } else {
            let default = self
                .bindings
                .default_compressor
                .as_deref()
                .ok_or_else(|| at(span, "no default compressor is configured"))?;
            let exact = !self
                .bindings
                .plugins
                .keys()
                .any(|alias| alias.eq_ignore_ascii_case(default));
            let binding = self.descriptor(default, exact, span)?;
            if !is_compressor(binding) {
                return Err(at(
                    span,
                    "default compressor requires a matching compressor manifest",
                ));
            }
            self.add_descriptor(track, binding.plugin_id.clone(), None, span)?
        };
        for arg in args {
            let parameter = arg
                .name
                .ok_or_else(|| at(arg.span, "compress requires named parameters"))?;
            self.emit(arg.span, "fx.setParamValue", json!({
                "trackId":track,"instanceId":instance,"parameterId":parameter,"value":display_value(&arg.value)?
            }))?;
        }
        Ok(())
    }

    fn clone_track(&mut self, slot: u16, expr: &Expr<'_>, span: Span) -> Result<(), LowerError> {
        if self.channels.contains_key(&slot) {
            return Err(at(span, "target channel already exists"));
        }
        let (source, except) = if let ExprKind::Call { callee, args } = &expr.kind
            && let ExprKind::Member {
                object,
                name: "except",
            } = &callee.kind
        {
            let source = self.track(object)?;
            let (selector, all) = match args.as_slice() {
                [selector] if selector.name.is_none() => (&selector.value, false),
                [selector, all] if selector.name.is_none() && all.name == Some("all") => {
                    let ExprKind::Literal(Literal::Bool(all)) = all.value.kind else {
                        return Err(at(all.span, "except all requires a boolean"));
                    };
                    (&selector.value, all)
                }
                _ => return Err(at(expr.span, "except requires one effect selector")),
            };
            let matches = self.matching_effects(&source, selector)?;
            if matches.is_empty() || (!all && matches.len() != 1) {
                return Err(at(
                    selector.span,
                    "effect is missing or ambiguous in clone exclusion",
                ));
            }
            (source, matches)
        } else {
            (self.track(expr)?, Vec::new())
        };

        let new = self.fresh(span)?;
        let original = self.model.tracks[&source].clone();
        let mut model = Track {
            kind: original.kind.clone(),
            name: original.name.clone(),
            effect_chain: Vec::new(),
            effects: BTreeMap::new(),
        };
        let mut instance_ids = BTreeMap::new();
        for instance in &original.effect_chain {
            if except.contains(instance) {
                continue;
            }
            let id = self.fresh(span)?;
            instance_ids.insert(instance.clone(), id.clone());
            model.effect_chain.push(id.clone());
            model.effects.insert(id, original.effects[instance].clone());
        }
        let outgoing: Vec<_> = self.model.routes.values().filter(|route|
            matches!(&route.source, OutputPort::Track { track_id, .. } if track_id == &source)).cloned().collect();
        let mut route_ids = BTreeMap::new();
        for mut route in outgoing {
            let id = self.fresh(span)?;
            route_ids.insert(route.route_id, id.clone());
            route.route_id = id.clone();
            if let OutputPort::Track { track_id, .. } = &mut route.source {
                track_id.clone_from(&new);
            }
            self.model.routes.insert(id, route);
        }
        self.emit(
            span,
            "track.clone",
            json!({
                "sourceTrackId":source,"newTrackId":new,"instanceIds":instance_ids,
                "routeIds":route_ids,"exceptInstanceIds":except,
            }),
        )?;
        self.model.tracks.insert(new.clone(), model);
        self.channels.insert(slot, new);
        Ok(())
    }
}

fn tempo_value<'a>(statement: &'a Statement<'a>) -> Option<&'a Expr<'a>> {
    match &statement.kind {
        StatementKind::Assign {
            target,
            op: AssignOp::Set,
            value,
        } if matches!(target.kind, ExprKind::Identifier("bpm")) => Some(value),
        StatementKind::Quick {
            command: "bpm",
            receiver: None,
            argument,
        } => Some(argument),
        _ => None,
    }
}

fn channel_slot(name: &str, prefix: &str) -> Option<u16> {
    name.strip_prefix(prefix)?
        .parse::<u16>()
        .ok()
        .filter(|slot| *slot > 0)
}

fn fx_chain<'a, 'b>(expr: &'b Expr<'a>) -> Result<&'b Expr<'a>, LowerError> {
    if let ExprKind::Member { object, name: "fx" } = &expr.kind {
        Ok(object)
    } else {
        Err(at(expr.span, "expected a track's FX chain"))
    }
}

fn one_arg<'a, 'b>(args: &'b [Argument<'a>], span: Span) -> Result<&'b Expr<'a>, LowerError> {
    if let [arg] = args
        && arg.name.is_none()
    {
        Ok(&arg.value)
    } else {
        Err(at(span, "expected one positional argument"))
    }
}

fn plugin_name<'a>(expr: &'a Expr<'_>) -> Result<(&'a str, bool), LowerError> {
    match &expr.kind {
        ExprKind::Identifier(name) => Ok((name, false)),
        ExprKind::Literal(Literal::String(name)) => Ok((name, true)),
        _ => Err(at(
            expr.span,
            "expected a plugin alias or quoted descriptor",
        )),
    }
}

fn slot_number(expr: &Expr<'_>) -> Result<u16, LowerError> {
    let n = number(expr, None)?;
    if (1.0..=f64::from(u16::MAX)).contains(&n) && n.fract() == 0.0 {
        Ok(n as u16)
    } else {
        Err(at(expr.span, "expected a positive integer slot"))
    }
}

fn number(expr: &Expr<'_>, unit: Option<Unit>) -> Result<f64, LowerError> {
    match &expr.kind {
        ExprKind::Literal(Literal::Number(n)) => Ok(*n),
        ExprKind::Literal(Literal::UnitNumber(n, actual)) if Some(*actual) == unit => Ok(*n),
        ExprKind::Unary {
            op: UnaryOp::Negate,
            value,
        } => Ok(-number(value, unit)?),
        ExprKind::Group(inner) => number(inner, unit),
        _ => Err(at(
            expr.span,
            "expected a numeric literal with the matching unit",
        )),
    }
}

fn display_value(expr: &Expr<'_>) -> Result<String, LowerError> {
    let result = match &expr.kind {
        ExprKind::Literal(Literal::Number(n)) => n.to_string(),
        ExprKind::Literal(Literal::UnitNumber(n, unit)) => format!(
            "{n}{}",
            match unit {
                Unit::Decibels => "dB",
                Unit::Hertz => "Hz",
                Unit::Kilohertz => "kHz",
                Unit::Milliseconds => "ms",
                Unit::Seconds => "s",
                Unit::Semitones => "st",
                Unit::Percent => "%",
                _ => return Err(at(expr.span, "unsupported plugin parameter unit")),
            }
        ),
        ExprKind::Literal(Literal::Ratio {
            numerator,
            denominator,
        }) => format!("{numerator}:{denominator}"),
        ExprKind::Unary {
            op: UnaryOp::Negate,
            value,
        } => format!("-{}", display_value(value)?),
        ExprKind::Group(inner) => display_value(inner)?,
        _ => return Err(at(expr.span, "expected a parameter value literal")),
    };
    Ok(result)
}

fn at(span: Span, message: &'static str) -> LowerError {
    LowerError { span, message }
}

fn marker_seek<'a, 's>(statement: &'a Statement<'s>) -> Option<&'a Expr<'s>> {
    let StatementKind::Expr(expr) = &statement.kind else {
        return None;
    };
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    let ExprKind::Member {
        object,
        name: "seekMarker",
    } = &callee.kind
    else {
        return None;
    };
    if !matches!(object.kind, ExprKind::Identifier("transport")) {
        return None;
    }
    one_arg(args, expr.span).ok()
}

#[cfg(test)]
mod native_calls {
    use super::*;

    #[test]
    fn standalone_library_engine_meter_and_render_calls_share_the_protocol() {
        let snapshot = Response {
            request_id: "snapshot".into(),
            revision: 7,
            status: Status::Applied,
            result: Some(json!({})),
            error: None,
        };
        for (route, args) in [
            ("engine.status", json!({})),
            ("service.paths", json!({})),
            ("engine.restart", json!({})),
            ("render.export", json!({"path":"Mix"})),
            ("render.stems", json!({"path":"Stems","trackIds":["track"]})),
            ("render.cancel", json!({"jobId":1})),
            (
                "track.set",
                json!({"trackId":"track","meterTap":"preFader","pan":0.2}),
            ),
            (
                "bus.create",
                json!({"trackId":"bus","name":"Return","kind":"return"}),
            ),
            (
                "fx.setMix",
                json!({"trackId":"track","instanceId":"fx","mix":0.5}),
            ),
            (
                "events.subscribe",
                json!({"kinds":["meters"],"metersHz":60}),
            ),
            ("recall.status", json!({})),
            (
                "recall.timeline",
                json!({"sourceIds":[1],"startFrame":0,"endFrame":1}),
            ),
            (
                "recall.export",
                json!({"sourceId":1,"startFrame":0,"endFrame":1,"path":"Export.wav"}),
            ),
            (
                "recall.send_to_sampler",
                json!({"sourceId":1,"startFrame":0,"endFrame":1,"path":"Sampler.wav"}),
            ),
            ("trace.graph", json!({})),
            (
                "patch.destinations",
                json!({"nodeName":"Engine","portName":"out"}),
            ),
            ("plugin.list", json!({})),
            ("plugin.scan", json!({"candidateId":"fixture"})),
        ] {
            let source = format!("call({route:?}, {:?})", args.to_string());
            let request = lower(
                &source,
                &snapshot,
                &Bindings::default(),
                "fixture".into(),
                || unreachable!(),
            )
            .unwrap();
            assert_eq!(request.command, route);
            assert_eq!(request.args, args);
            assert_eq!(request.expected_revision, Some(7));
        }
    }
}
