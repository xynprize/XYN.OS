let
  src = builtins.toPath (builtins.getEnv "PWD");
  f = builtins.getFlake (toString src);
  p = f.inputs.nixpkgs.legacyPackages.x86_64-linux;
  cfg = f.nixosConfigurations.xyn-vbox.config;
  scores = builtins.filter (x: (x.pname or "") == "xyn-score") cfg.environment.systemPackages;
  score = builtins.head scores;
  examples = f.outPath + "/packages/xyn-score/examples";
  rms = p.writeText "rms.py" ''
    import array, math, sys, wave
    with wave.open(sys.argv[1]) as w:
        assert w.getsampwidth() == 2
        samples = array.array("h", w.readframes(w.getnframes()))
        value = math.sqrt(sum(x*x for x in samples)/len(samples))/32768
        print("samples",len(samples),"RMS",value)
        assert value > 0.0001
  '';
in
assert cfg.xyn.apps.score && builtins.length scores == 1;
builtins.trace "PASS xyn-vbox xyn.apps.score enabled, systemPackages contains ${score}" (
p.testers.runNixOSTest {
  name = "score151";
  nodes.machine = {
    environment.systemPackages = [ score p.fluidsynth p.python3 ];
    virtualisation.memorySize = 1536;
  };
  testScript = ''
    machine.wait_for_unit("multi-user.target")
    print(machine.succeed("readlink -f $(command -v xyn-score)"))
    sf = machine.succeed("find ${p.soundfont-fluid} -iname '*.sf2' | head -1").strip()
    assert sf
    print(sf)
    for song in ["01-arpeggio","02-chords-and-layers","03-polyrhythm"]:
        print(machine.succeed(f"xyn-score build ${examples}/{song}.xyn -o /tmp/{song}.mid && sha256sum /tmp/{song}.mid"))
        print(machine.succeed(f"fluidsynth -ni -F /tmp/{song}.wav -T wav -O s16 {sf} /tmp/{song}.mid && python3 ${rms} /tmp/{song}.wav"))
        print("PASS", song)
  '';
})

