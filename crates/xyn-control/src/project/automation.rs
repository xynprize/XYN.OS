use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use xyn_protocol::{
    AutomationCurve, AutomationSetPoints, AutomationTarget, AutomationValue, Error, ErrorCode,
    MAX_AUTOMATION_POINTS, NormalizedPoint,
};

use super::{Project, error, invalid, require_space, validate_label};

const MAX_LANES: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lane {
    pub(super) target: AutomationTarget,
    curve: AutomationCurve,
    points: Vec<NormalizedPoint>,
}

impl Project {
    /// O(points + target lookup) to replace a single lane.
    pub(super) fn set_automation(&mut self, args: &AutomationSetPoints) -> Result<(), Error> {
        if args.points.is_empty() || args.points.len() > MAX_AUTOMATION_POINTS {
            return Err(invalid("automation requires 1–256 points"));
        }
        let points = args
            .points
            .iter()
            .map(|point| match point.value {
                AutomationValue::Normalized(value) => Ok(NormalizedPoint {
                    tick: point.tick,
                    value,
                }),
                AutomationValue::Display(_) => Err(invalid(
                    "automation values must be normalized before model application",
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let target = args.target.clone();
        self.insert_lane(
            lane_key(&target),
            Lane {
                target,
                curve: args.curve,
                points,
            },
        )
    }

    /// O(log lanes) for a target keyed lane.
    pub(super) fn clear_automation(&mut self, target: &AutomationTarget) -> Result<(), Error> {
        let key = lane_key(target);
        if self
            .automation_lanes
            .get(&key)
            .is_none_or(|lane| lane.target != *target)
        {
            return Err(error(ErrorCode::NotFound, "automation lane not found"));
        }
        self.automation_lanes.remove(&key);
        Ok(())
    }

    fn insert_lane(&mut self, key: String, lane: Lane) -> Result<(), Error> {
        match &lane.target {
            AutomationTarget::TrackGain { track_id } => {
                if !self.tracks.contains_key(track_id) {
                    return Err(error(ErrorCode::NotFound, "automation track not found"));
                }
            }
            AutomationTarget::PluginParameter {
                track_id,
                instance_id,
                parameter_id,
            } => {
                self.plugin_id(track_id, instance_id)?;
                validate_label(parameter_id)?;
            }
        }
        if lane.points.is_empty()
            || lane.points.len() > MAX_AUTOMATION_POINTS
            || lane.points.iter().any(|p| !(0.0..=1.0).contains(&p.value))
            || lane
                .points
                .windows(2)
                .any(|pair| pair[0].tick >= pair[1].tick)
        {
            return Err(invalid(
                "automation points must be normalized and strictly ordered by tick",
            ));
        }
        if !self.automation_lanes.contains_key(&key) {
            require_space(self.automation_lanes.len(), MAX_LANES)?;
        }
        self.automation_lanes.insert(key, lane);
        Ok(())
    }

    /// O(lanes × log instances + copied points + destination validation).
    pub(super) fn copy_automation(
        &mut self,
        source: &str,
        destination: &str,
        instance_ids: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        let copies: Vec<_> = self
            .automation_lanes
            .values()
            .filter_map(|lane| {
                let target = match &lane.target {
                    AutomationTarget::TrackGain { track_id } if track_id == source => {
                        AutomationTarget::TrackGain {
                            track_id: destination.into(),
                        }
                    }
                    AutomationTarget::PluginParameter {
                        track_id,
                        instance_id,
                        parameter_id,
                    } if track_id == source => AutomationTarget::PluginParameter {
                        track_id: destination.into(),
                        instance_id: instance_ids.get(instance_id)?.clone(),
                        parameter_id: parameter_id.clone(),
                    },
                    _ => return None,
                };
                Some(Lane {
                    target,
                    curve: lane.curve,
                    points: lane.points.clone(),
                })
            })
            .collect();
        for lane in copies {
            self.insert_lane(lane_key(&lane.target), lane)?;
        }
        Ok(())
    }

    /// O(lanes) to clear both track and contained plugin targets.
    pub(super) fn remove_track_lanes(&mut self, id: &str) {
        self.automation_lanes.retain(|_, lane| match &lane.target {
            AutomationTarget::TrackGain { track_id }
            | AutomationTarget::PluginParameter { track_id, .. } => track_id != id,
        });
    }

    /// O(lanes) to clear the removed plugin instance's targets.
    pub(super) fn remove_instance_lanes(&mut self, id: &str) {
        self.automation_lanes.retain(|_, lane| {
            !matches!(&lane.target,
            AutomationTarget::PluginParameter { instance_id, .. } if instance_id == id)
        });
    }

    /// O(total points + target lookups) validation of persisted lanes.
    pub(super) fn restore_automation(
        &mut self,
        lanes: BTreeMap<String, Lane>,
    ) -> Result<(), Error> {
        for (key, lane) in lanes {
            if key != lane_key(&lane.target) {
                return Err(invalid("automation lane key does not match its target"));
            }
            self.insert_lane(key, lane)?;
        }
        Ok(())
    }
}

fn lane_key(target: &AutomationTarget) -> String {
    match target {
        AutomationTarget::TrackGain { track_id } => format!("gain:{track_id}"),
        AutomationTarget::PluginParameter {
            instance_id,
            parameter_id,
            ..
        } => format!("fx:{instance_id}:{parameter_id}"),
    }
}
