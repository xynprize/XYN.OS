//! Silent transport and project acknowledgment for the standalone binary.
use serde_json::Value;
use xyn_control::EngineControl;
use xyn_protocol::{
    Command, Error, ErrorCode, LaunchPlan, TransportCommand, TransportMode, TransportState,
};

#[derive(Debug, Default)]
pub struct NullEngine {
    transport: TransportState,
}

fn unavailable(message: &str) -> Error {
    Error {
        code: ErrorCode::Unsupported,
        message: message.into(),
        cycle_path: Vec::new(),
    }
}

impl EngineControl for NullEngine {
    /// Silent anyway: nothing to switch.
    fn set_play_mode(
        &mut self,
        _mode: &xyn_protocol::PlayMode,
        _project: &serde_json::Value,
    ) -> Result<TransportState, Error> {
        self.transport.position_ticks = 0;
        Ok(self.transport)
    }

    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        if matches!(
            command,
            Command::FxAdd(_)
                | Command::FxSetParam(_)
                | Command::FxBypass(_)
                | Command::FxSetMix(_)
                | Command::FxSetParamValue(_)
        ) {
            return Err(unavailable("xynd has no plugin host"));
        }
        Ok(())
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        for (index, command) in commands.iter().enumerate() {
            self.apply(command).map_err(|err| (Some(index), err))?;
        }
        Ok(())
    }

    fn transport(&mut self, command: TransportCommand) -> Result<TransportState, Error> {
        match command {
            TransportCommand::Play => self.transport.mode = TransportMode::Playing,
            TransportCommand::Stop => self.transport.mode = TransportMode::Stopped,
            TransportCommand::Record => {
                return Err(unavailable("xynd has no audio engine to record with"));
            }
            TransportCommand::Seek(tick) => self.transport.position_ticks = tick,
            TransportCommand::SetTempo(bpm) => self.transport.bpm = bpm,
        }
        Ok(self.transport)
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }

    fn launch_session(&mut self, _: &LaunchPlan) -> Result<(), Error> {
        Ok(())
    }
}
