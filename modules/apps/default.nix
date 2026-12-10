# Xyn programs from the pinned Rust workspace (ADR 005, docs/13): the `xyn` CLI and REPL, the
# `xyn-tui` mixer and editors, render, fixture and trace tools, and the MCP bridge.
# A host runs one control service on the socket those programs use: `xynd` with the Maolan engine
# (ADR 004), which plays through PipeWire, or the silent preview, which serves the real project
# model and history with no audio engine.
{
  config,
  lib,
  pkgs,
  utils,
  ...
}:
let
  cfg = config.xyn.apps;
  inherit (pkgs.callPackage ../../rust.nix { }) workspace;
  engine = pkgs.callPackage ../../engine/maolan { };
in
{
  options.xyn.apps = {
    enable = lib.mkEnableOption "the Xyn command-line and terminal programs" // {
      default = true;
    };
    previewService = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Start the silent preview control service in every user session, on the socket `xyn` and
        `xyn-tui` use, with projects in ~/XynOS/Projects. It makes no sound, records nothing and
        loads no plugins: for tests of the clients alone. Use `engineService` to hear a project.
      '';
    };
    engineService = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Start `xynd`, the control service with the Maolan audio engine (`xynd-maolan`), in every
        user session: the socket `xyn` and `xyn-tui` use, projects in ~/XynOS/Projects, sound
        through PipeWire. It recovers the last attached project at start and saves it on stop.
        Recording, instruments and plug-ins are refused until they are wired (engine/maolan).
        Users must be in the `audio` group, which has the real-time limits the engine asks for.
      '';
    };
    engineDevice = lib.mkOption {
      type = lib.types.str;
      default = "pipewire";
      example = "hw:1";
      description = ''
        ALSA PCM the engine plays through. PipeWire's own (the default) shares the card with every
        other program; a `hw:` device gives the engine the card alone.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = !(cfg.previewService && cfg.engineService);
        message = "xyn.apps: previewService and engineService serve the same socket; enable one.";
      }
      {
        assertion = cfg.engineService -> config.xyn.audio.enable;
        message = "xyn.apps.engineService plays through PipeWire and needs xyn.audio.enable.";
      }
    ];

    environment.systemPackages = [ workspace ] ++ lib.optional cfg.engineService engine;

    systemd.user.services.xyn-control-preview = lib.mkIf cfg.previewService {
      description = "XynOS control service (silent preview, no audio engine)";
      wantedBy = [ "default.target" ];
      serviceConfig = {
        ExecStart = "${workspace}/bin/xyn-control-preview";
        # systemd removes the directory when the service stops, so no socket outlives it.
        RuntimeDirectory = "xyn";
        RuntimeDirectoryMode = "0700";
        Restart = "on-failure";
      };
    };

    systemd.user.services.xynd = lib.mkIf cfg.engineService {
      description = "XynOS control service with the Maolan audio engine";
      wantedBy = [ "default.target" ];
      wants = [ "pipewire.service" ];
      after = [
        "pipewire.service"
        "wireplumber.service"
      ];
      environment.RUST_LOG = "warn,xyn_engine_maolan=info";
      serviceConfig = {
        # READY=1 once the engine is open, the last project recovered and the socket bound.
        Type = "notify";
        NotifyAccess = "main";
        ExecStart = "${engine}/bin/xynd-maolan --device ${utils.escapeSystemdExecArg cfg.engineDevice}";
        RuntimeDirectory = "xyn";
        RuntimeDirectoryMode = "0700";
        # Maolan's audio thread asks for SCHED_FIFO 18 and locks its memory (mlockall). musnix
        # (modules/audio) gives the audio group these limits; the unit asks for them explicitly.
        LimitRTPRIO = 95;
        LimitMEMLOCK = "infinity";
        # SIGTERM saves the attached project; give a large one time to reach the disk.
        TimeoutStopSec = 30;
        Restart = "on-failure";
        # 2: bad configuration, 3: already running. Restarting would not help either.
        RestartPreventExitStatus = "2 3";
      };
    };
  };
}
