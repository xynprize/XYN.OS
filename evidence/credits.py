import json
machine.wait_for_unit("multi-user.target")
print(machine.succeed("uname -r; runuser -u developer -- id; runuser -u developer -- ls -l /etc/xynos/credits/"))
for name in ["CREDITS.md", "LICENSE", "THIRD-PARTY-RUST.md", "system-packages.json"]:
    path = "/etc/xynos/credits/" + name
    size = int(machine.succeed("runuser -u developer -- wc -c " + path).split()[0])
    assert size > 0, name
    print("PASS developer read", name, size, "bytes")
    if name.endswith(".json"):
        data = json.loads(machine.succeed("runuser -u developer -- cat " + path))
        assert isinstance(data, list) and data and all("name" in p for p in data)
        print("PASS package count", len(data))
    else:
        print(machine.succeed("runuser -u developer -- head -c 100 " + path))
print("PASS credits boot and read")
