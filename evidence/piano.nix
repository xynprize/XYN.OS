let
  src = builtins.toPath (builtins.getEnv "PWD");
  f = builtins.getFlake (toString src);
  pkgs = f.inputs.nixpkgs.legacyPackages.x86_64-linux;
  inherit (pkgs) lib;
  module = src + "/modules/piano.nix";
  rule = builtins.head (lib.evalModules {
    specialArgs = { inherit pkgs; };
    modules = [ module {
      options.services.udev.packages = lib.mkOption { type = lib.types.listOf lib.types.package; };
      config.xyn.piano.keyboard = { path = "fixture-a"; serial = "Keyboard_1"; };
    } ];
  }).config.services.udev.packages;
  devices = pkgs.writeText "keys.py" ''
    import os, fcntl, struct, time
    def create(name):
        fd=os.open('/dev/uinput',os.O_WRONLY|os.O_NONBLOCK)
        fcntl.ioctl(fd,0x40045564,1)
        for code in range(1,89): fcntl.ioctl(fd,0x40045565,code)
        os.write(fd,struct.pack('80sHHHHI',name,3,1,1,1,0)+bytes(1024))
        fcntl.ioctl(fd,0x5501)
        return fd
    a,b=create(b'FixtureA'),create(b'FixtureB')
    while not os.path.exists('/tmp/drop'): time.sleep(.1)
    os.close(a)
    time.sleep(300)
  '';
in assert import (src + "/tests/nixos/piano.nix") { inherit lib; };
pkgs.testers.runNixOSTest {
  name = "piano-seat";
  nodes.machine = {
    imports = [ module ];
    environment.systemPackages = [ pkgs.kbd ];
    boot.kernelModules = [ "uinput" ];
    users.users.player.isNormalUser = true;
    services.getty.autologinUser = "player";
    environment.etc."piano-fixture".source = "${rule}/lib/udev/rules.d/71-xyn-piano.rules";
    services.udev.packages = [ (pkgs.writeTextFile {
      name = "fixture-identities";
      destination = "/lib/udev/rules.d/69-fixture.rules";
      text = ''
        KERNEL=="event*", ATTRS{name}=="FixtureA", ENV{ID_PATH}="fixture-a", ENV{ID_SERIAL}="Keyboard_1", SYMLINK+="input/key-a"
        KERNEL=="event*", ATTRS{name}=="FixtureB", ENV{ID_PATH}="fixture-b", ENV{ID_SERIAL}="Keyboard_1", SYMLINK+="input/key-b"
      '';
    }) ];
    systemd.services.fixtures = {
      wantedBy = [ "multi-user.target" ];
      script = "${pkgs.python3}/bin/python ${devices}";
    };
  };
  testScript = ''
    machine.wait_for_unit("multi-user.target")
    machine.wait_until_succeeds("loginctl show-seat seat0 -p ActiveSession | grep '=.'", timeout=60)
    print(machine.succeed("loginctl; ls -l /dev/input; systemctl status fixtures"))
    machine.succeed("udevadm trigger --action=add --subsystem-match=input; udevadm settle")
    machine.wait_until_succeeds("test -c /dev/input/key-a && test -c /dev/input/key-b", timeout=60)
    def opened(key: str) -> bool:
        return machine.execute("runuser -u player -- head -c0 /dev/input/"+key)[0] == 0
    assert not opened("key-a") and not opened("key-b") and not opened("xyn-piano")
    print("PASS default denial")
    machine.succeed("mkdir -p /run/udev/rules.d; cp /etc/piano-fixture /run/udev/rules.d/71-xyn-piano.rules; udevadm control --reload; udevadm trigger --action=add --subsystem-match=input; udevadm settle")
    print(machine.succeed("ls -l /dev/input; udevadm info /dev/input/key-a"))
    assert opened("key-a") and opened("xyn-piano") and not opened("key-b")
    print("PASS only selected device accessible")
    machine.succeed("${pkgs.kbd}/bin/chvt 9")
    machine.wait_until_fails("runuser -u player -- head -c0 /dev/input/key-a", timeout=20)
    assert not opened("xyn-piano") and not opened("key-b")
    print("PASS inactive seat denied new opens")
    machine.succeed("${pkgs.kbd}/bin/chvt 1")
    machine.wait_until_succeeds("runuser -u player -- head -c0 /dev/input/xyn-piano", timeout=20)
    print("PASS active seat restored")
    machine.succeed("touch /tmp/drop")
    machine.wait_until_succeeds("test ! -L /dev/input/key-a && test ! -L /dev/input/xyn-piano", timeout=15)
    assert not opened("xyn-piano") and not opened("key-b")
    print("PASS unplug without fallback")
  '';
}





