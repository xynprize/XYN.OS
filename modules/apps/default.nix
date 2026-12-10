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
  inherit (pkgs.callPackage ../../rust.nix { }) workspace sampler-clap;
  engine = pkgs.callPackage ../../engine/maolan { };
  plugin-host = pkgs.callPackage ../../engine/maolan-plugin-host { };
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
        Start `xynd` with its silent engine in every user session, on the socket `xyn` and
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
        Maolan's plug-in host and the Xyn Sampler (CLAP `org.xynos.sampler`) come with it, for
        instrument tracks; recording, instruments and plug-ins are refused until the adapter
        wires them (engine/maolan). Users must be in the `audio` group, which has the real-time
        limits the engine asks for.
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

    environment.systemPackages = [
      workspace
    ]
    ++ lib.optionals cfg.engineService [
      engine
      plugin-host
      sampler-clap
    ];
    # CLAP plug-ins from system packages, the Xyn Sampler among them, in
    # /run/current-system/sw/lib/clap (xynd's CLAP_PATH below).
    environment.pathsToLink = lib.mkIf cfg.engineService [ "/lib/clap" ];

    systemd.user.services.xyn-control-preview = lib.mkIf cfg.previewService {
      description = "XynOS control service (xynd, silent engine)";
      wantedBy = [ "default.target" ];
      serviceConfig = {
        # READY=1 once the last project is recovered and the socket bound.
        Type = "notify";
        NotifyAccess = "main";
        ExecStart = "${workspace}/bin/xynd";
        # systemd removes the directory when the service stops, so no socket outlives it.
        RuntimeDirectory = "xyn";
        RuntimeDirectoryMode = "0700";
        # SIGTERM saves the attached project.
        TimeoutStopSec = 30;
        Restart = "on-failure";
        # 2: bad configuration, 3: already running. Restarting would not help either.
        RestartPreventExitStatus = "2 3";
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
      environment = {
        RUST_LOG = "warn,xyn_engine_maolan=info";
        # Maolan runs every plug-in in a separate host process, and finds a CLAP by its ID by
        # running that host's scan. Name the host exactly rather than rely on PATH.
        MAOLAN_PLUGIN_HOST = lib.getExe plugin-host;
        # Where the scan looks besides ~/.clap and ~/.local/lib/clap: the user's profiles and the
        # system's, as musnix sets it for login sessions. %h and %u are systemd's home and user.
        CLAP_PATH = lib.concatStringsSep ":" [
          "%h/.nix-profile/lib/clap"
          "/etc/profiles/per-user/%u/lib/clap"
          "/run/current-system/sw/lib/clap"
        ];
      };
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
        # The engine itself waits up to 20 s for a sound device; past that, pace the retries so
        # systemd's start limit (5 in 10 s) does not give up within a second.
        RestartSec = 2;
        # 2: bad configuration, 3: already running. Restarting would not help either.
        RestartPreventExitStatus = "2 3";
      };
    };
  };
}
