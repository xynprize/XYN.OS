use super::{Project, error, invalid, require_space, validate_id, validate_label};
use xyn_protocol::{Command, Error, ErrorCode, LoopRegion, MAX_MARKERS, Marker};

impl Project {
    pub(super) fn set_loop(&mut self, region: LoopRegion) -> Result<(), Error> {
        if region.start_tick >= region.end_tick {
            return Err(invalid("loop end must follow its start"));
        }
        self.loop_region = Some(region);
        Ok(())
    }

    pub(crate) fn loop_region(&self) -> Option<&LoopRegion> {
        self.loop_region.as_ref()
    }

    /// O(log markers). Find the first marker strictly after the acknowledged position.
    pub(crate) fn next_marker(&self, tick: u32) -> Option<&Marker> {
        self.markers
            .get(self.markers.partition_point(|marker| marker.tick <= tick))
    }

    pub(crate) fn marker_tick(&self, id: &str) -> Result<u32, Error> {
        Ok(self.markers[self.find_marker(id)?].tick)
    }

    pub(crate) fn transport_metadata_changed(&self, previous: &Self) -> bool {
        self.loop_region != previous.loop_region || self.markers != previous.markers
    }

    fn find_marker(&self, id: &str) -> Result<usize, Error> {
        self.markers
            .iter()
            .position(|marker| marker.marker_id == id)
            .ok_or_else(|| error(ErrorCode::NotFound, "marker not found"))
    }

    /// O(markers) validation and insertion, with stable order at equal ticks.
    pub(super) fn add_marker(&mut self, marker: Marker) -> Result<(), Error> {
        validate_id(&marker.marker_id)?;
        validate_label(&marker.name)?;
        require_space(self.markers.len(), MAX_MARKERS)?;
        if self.find_marker(&marker.marker_id).is_ok() {
            return Err(invalid("marker ID already exists"));
        }
        let index = self
            .markers
            .partition_point(|old| (old.tick, &old.marker_id) < (marker.tick, &marker.marker_id));
        self.markers.insert(index, marker);
        Ok(())
    }

    /// O(markers), with move re-inserting the entry at its new position.
    pub(super) fn edit_marker(&mut self, command: &Command) -> Result<(), Error> {
        match command {
            Command::MarkerAdd(marker) => self.add_marker(marker.clone())?,
            Command::MarkerMove(args) => {
                let index = self.find_marker(&args.marker_id)?;
                let mut marker = self.markers.remove(index);
                marker.tick = args.tick;
                self.add_marker(marker)?;
            }
            Command::MarkerRename(args) => {
                validate_label(&args.name)?;
                let index = self.find_marker(&args.marker_id)?;
                self.markers[index].name.clone_from(&args.name);
            }
            Command::MarkerRemove(args) => {
                let index = self.find_marker(&args.marker_id)?;
                self.markers.remove(index);
            }
            _ => unreachable!("marker edit"),
        }
        Ok(())
    }
}
