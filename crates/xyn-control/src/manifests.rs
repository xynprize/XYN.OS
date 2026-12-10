//! Host-registered descriptors and control-thread parameter normalization.

use bigdecimal::{BigDecimal, ToPrimitive};
use std::collections::{BTreeMap, BTreeSet};

use xyn_protocol::{
    AutomationTarget, AutomationValue, Command, Error, ErrorCode, FxSetParam, FxSetParamValue,
    MAX_AUTOMATION_POINTS, PLUGIN_MANIFEST_SCHEMA_VERSION, ParameterConversion, ParameterSpec,
    ParameterType, ParameterUnit, PluginInputKind, PluginManifest,
};

use crate::project::{MAX_LABEL_CHARS, MAX_PARAMETERS_PER_EFFECT, Project, error, validate_label};

#[derive(Debug, Default)]
pub(crate) struct Manifests {
    manifests: BTreeMap<String, PluginManifest>,
    hashes: BTreeMap<String, String>,
}

impl Manifests {
    /// O(versions + parameters + inputs log inputs) validation plus catalog insertion.
    pub(crate) fn register(
        &mut self,
        manifest: PluginManifest,
        version: &str,
    ) -> Result<(), Error> {
        if manifest.schema_version != PLUGIN_MANIFEST_SCHEMA_VERSION {
            return Err(error(
                ErrorCode::Unsupported,
                "unsupported plugin manifest schema version",
            ));
        }
        validate_label(&manifest.plugin_id)?;
        validate_label(&manifest.display_name)?;
        validate_label(version)?;
        for compatible in &manifest.compatible_plugin_versions {
            validate_label(compatible)?;
        }
        if !manifest
            .compatible_plugin_versions
            .iter()
            .any(|compatible| compatible == version)
        {
            return Err(error(
                ErrorCode::Unsupported,
                "installed plugin version is not compatible with manifest",
            ));
        }
        if self.manifests.contains_key(&manifest.plugin_id) {
            return Err(invalid(
                "a manifest is already registered for this plugin ID",
            ));
        }
        if manifest.parameters.len() > MAX_PARAMETERS_PER_EFFECT {
            return Err(error(
                ErrorCode::ResourceLimit,
                "plugin manifest has too many parameters",
            ));
        }
        for (id, parameter) in &manifest.parameters {
            validate_label(id)?;
            validate_label(&parameter.display_name)?;
            validate_spec(parameter)?;
        }
        let mut ports = BTreeSet::new();
        for input in &manifest.inputs {
            validate_label(&input.name)?;
            let sidechain = input.kind == PluginInputKind::Sidechain;
            if input.channels == 0 || !ports.insert((sidechain, input.bus)) {
                return Err(invalid(
                    "plugin input buses must have channels and unique IDs within their namespace",
                ));
            }
        }
        self.manifests.insert(manifest.plugin_id.clone(), manifest);
        Ok(())
    }

    pub(crate) fn register_build(
        &mut self,
        manifest: PluginManifest,
        version: &str,
        hash: &str,
    ) -> Result<(), Error> {
        if !crate::storage::valid_hash(hash) {
            return Err(invalid("expected a lowercase SHA-256 build hash"));
        }
        let id = manifest.plugin_id.clone();
        self.register(manifest, version)?;
        self.hashes.insert(id, hash.into());
        Ok(())
    }

    pub(crate) fn display_name(&self, id: &str) -> Option<&str> {
        self.manifests
            .get(id)
            .map(|manifest| manifest.display_name.as_str())
    }

    pub(crate) fn has_descriptor(&self, id: &str) -> bool {
        self.manifests.contains_key(id)
    }

    pub(crate) fn build_info(&self, id: &str) -> (Option<u32>, Option<&str>) {
        (
            self.manifests
                .get(id)
                .map(|manifest| manifest.schema_version),
            self.hashes.get(id).map(String::as_str),
        )
    }

    /// O(log tracks + log effects + log manifests + log parameters + value length).
    pub(crate) fn normalize(
        &self,
        project: &Project,
        args: &FxSetParamValue,
    ) -> Result<Command, Error> {
        let value = self.normalize_parameter(
            project,
            &args.track_id,
            &args.instance_id,
            &args.parameter_id,
            &args.value,
        )?;
        Ok(Command::FxSetParam(FxSetParam {
            track_id: args.track_id.clone(),
            instance_id: args.instance_id.clone(),
            parameter_id: args.parameter_id.clone(),
            value,
            gesture_id: args.gesture_id.clone(),
        }))
    }

    /// O(points × (manifest lookup + display length)); control-thread conversion.
    pub(crate) fn normalize_edit(
        &self,
        project: &Project,
        command: Command,
    ) -> Result<Command, Error> {
        match command {
            Command::FxSetParamValue(args) => self.normalize(project, &args),
            Command::AutomationSetPoints(mut args) => {
                if args.points.is_empty() || args.points.len() > MAX_AUTOMATION_POINTS {
                    return Err(invalid("automation requires 1–256 points"));
                }
                for point in &mut args.points {
                    let AutomationValue::Display(display) = &point.value else {
                        continue;
                    };
                    let value = match &args.target {
                        AutomationTarget::TrackGain { .. } => {
                            let (unit, db) = parse_display(display, None)?;
                            let min = f64::from(xyn_model::GainDb::MIN);
                            let max = f64::from(xyn_model::GainDb::MAX);
                            if unit != ParameterUnit::Decibels || !(min..=max).contains(&db) {
                                return Err(invalid(
                                    "track gain display value must be in dB and within the mixer range",
                                ));
                            }
                            ((db - min) / (max - min)) as f32
                        }
                        AutomationTarget::PluginParameter {
                            track_id,
                            instance_id,
                            parameter_id,
                        } => self.normalize_parameter(
                            project,
                            track_id,
                            instance_id,
                            parameter_id,
                            display,
                        )?,
                    };
                    point.value = AutomationValue::Normalized(value);
                }
                Ok(Command::AutomationSetPoints(args))
            }
            command => Ok(command),
        }
    }

    fn normalize_parameter(
        &self,
        project: &Project,
        track_id: &str,
        instance_id: &str,
        parameter_id: &str,
        display: &str,
    ) -> Result<f32, Error> {
        project.require_available_plugin(track_id, instance_id)?;
        let plugin_id = project.plugin_id(track_id, instance_id)?;
        let manifest = self.manifests.get(plugin_id).ok_or_else(|| {
            error(
                ErrorCode::Unsupported,
                "plugin has no compatible manifest; use fx.setParam",
            )
        })?;
        let spec = manifest.parameters.get(parameter_id).ok_or_else(|| {
            error(
                ErrorCode::NotFound,
                "parameter ID not found in plugin manifest",
            )
        })?;
        let (unit, value) = parse_display(display, Some((spec.min, spec.max)))?;
        if unit != spec.unit {
            return Err(invalid("display unit does not match the plugin parameter"));
        }
        if !(spec.min..=spec.max).contains(&value) {
            return Err(invalid(
                "display value is outside the declared parameter range",
            ));
        }
        if spec.value_type == ParameterType::Integer && value.fract() != 0.0 {
            return Err(invalid("parameter requires an integer display value"));
        }
        let value = match spec.conversion {
            ParameterConversion::Linear => (value - spec.min) / (spec.max - spec.min),
            ParameterConversion::Logarithmic => {
                (value.ln() - spec.min.ln()) / (spec.max.ln() - spec.min.ln())
            }
        };
        Ok(value as f32)
    }
}

fn validate_spec(spec: &ParameterSpec) -> Result<(), Error> {
    if !spec.min.is_finite() || !spec.max.is_finite() || spec.min >= spec.max {
        return Err(invalid(
            "manifest parameter requires a finite increasing range",
        ));
    }
    if spec.value_type == ParameterType::Integer
        && (spec.min.fract() != 0.0 || spec.max.fract() != 0.0)
    {
        return Err(invalid("integer parameter requires integer range bounds"));
    }
    if spec.unit == ParameterUnit::Ratio && spec.min <= 0.0 {
        return Err(invalid("ratio parameters require positive range bounds"));
    }
    match spec.conversion {
        ParameterConversion::Linear if !(spec.max - spec.min).is_finite() => {
            Err(invalid("parameter span is too large"))
        }
        ParameterConversion::Logarithmic if spec.min <= 0.0 || spec.min.ln() == spec.max.ln() => {
            Err(invalid(
                "logarithmic parameters require distinct positive log bounds",
            ))
        }
        _ => Ok(()),
    }
}

fn parse_display(
    value: &str,
    ratio_bounds: Option<(f64, f64)>,
) -> Result<(ParameterUnit, f64), Error> {
    if value.chars().count() > MAX_LABEL_CHARS {
        return Err(invalid("display value exceeds length limit"));
    }
    let value = value.trim();
    if let Some((left, right)) = value.split_once(':') {
        let valid_term = |term: &str| -> Result<BigDecimal, Error> {
            if finite_number(term)? <= 0.0 {
                return Err(invalid("expected a positive ratio term"));
            }
            term.trim()
                .parse()
                .map_err(|_| invalid("invalid decimal ratio term"))
        };
        let left = valid_term(left)?;
        let right = valid_term(right)?;
        let bound = |value: f64| {
            value
                .to_string()
                .parse::<BigDecimal>()
                .expect("finite manifest bounds")
        };
        if let Some((min, max)) = ratio_bounds
            && (left < bound(min) * &right || left > bound(max) * &right)
        {
            return Err(invalid(
                "display value is outside the declared parameter range",
            ));
        }
        let ratio = (&left / &right).to_f64().unwrap_or(f64::NAN);
        if !ratio.is_finite() || ratio <= 0.0 {
            return Err(invalid(
                "expected two positive finite ratio terms and a finite ratio",
            ));
        }
        return Ok((ParameterUnit::Ratio, ratio));
    }
    let lower = value.to_ascii_lowercase();
    let units = [
        ("khz", ParameterUnit::Hertz, 1000.0),
        ("hz", ParameterUnit::Hertz, 1.0),
        ("db", ParameterUnit::Decibels, 1.0),
        ("ms", ParameterUnit::Milliseconds, 1.0),
        ("s", ParameterUnit::Milliseconds, 1000.0),
        ("st", ParameterUnit::Semitones, 1.0),
        ("%", ParameterUnit::Percent, 1.0),
    ];
    for (suffix, unit, scale) in units {
        if let Some(number) = lower.strip_suffix(suffix) {
            let scaled = finite_number(number)? * scale;
            if !scaled.is_finite() {
                return Err(invalid("display value overflows its unit conversion"));
            }
            return Ok((unit, scaled));
        }
    }
    Ok((ParameterUnit::Unitless, finite_number(value)?))
}

fn finite_number(value: &str) -> Result<f64, Error> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| invalid("expected a finite number and an optional supported unit"))
}

fn invalid(message: &str) -> Error {
    error(ErrorCode::InvalidArgument, message)
}
