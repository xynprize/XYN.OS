import json, math, shlex, struct, time, wave
from pathlib import Path
base = Path("/mnt/d/agent-wt/xynos-vm-verify/evidence")
def dev(cmd):
    return machine.succeed("runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c " + shlex.quote(cmd))
def point(x,y):
    machine.qmp_client.send("input-send-event", {"events":[
        {"type":"abs","data":{"axis":axis,"value":int(pos*32767/size)}}
        for axis,pos,size in [("x",x,1280),("y",y,800)]]})
    time.sleep(.18)
def button(down):
    machine.qmp_client.send("input-send-event", {"events":[{"type":"btn","data":{"down":down,"button":"left"}}]})
    time.sleep(.35)
def gesture(x,y,u=None,v=None):
    point(x-4,y)
    point(x,y)
    button(True)
    if u is not None:
        for i in range(1,11):
            point(x+(u-x)*i/10,y+(v-y)*i/10)
    button(False)
    time.sleep(2)
machine.start()
machine.wait_for_unit("display-manager.service")
machine.wait_until_succeeds("pgrep -f sddm-greeter",timeout=120)
time.sleep(40)
machine.send_chars("xyn\n")
machine.wait_until_succeeds("pgrep -u developer plasmashell",timeout=180)
machine.wait_for_unit("xyn-shell.service","developer",timeout=180)
time.sleep(12)
with wave.open("/tmp/tone135.wav","wb") as w:
    w.setparams((1,2,48000,0,"NONE","NONE"))
    w.writeframes(struct.pack("<480h",*[round(8192*math.sin(math.tau*i/48)) for i in range(480)])*1200)
dev("mkdir -p ~/Kit ~/.config/xyn")
machine.copy_from_host("/tmp/tone135.wav","/home/developer/Kit/Tone.wav")
config = json.dumps({"browserFolders":[{"name":"Test Kit","path":"/home/developer/Kit"}]})
dev("echo "+shlex.quote(config)+" > ~/.config/xyn/shell.json")
print(dev("wpctl status; which pw-play pw-record pactl || true"))
time.sleep(4)
machine.screenshot("folders135")
for line_no in range(100):
    for wait in range(600):
        lines=(base/"actions135stock.txt").read_text().splitlines()
        if len(lines)>line_no: break
        time.sleep(1)
    else: raise TimeoutError("No further actions")
    line=lines[line_no]
    print("ACTION",line,flush=True)
    op,*args=line.split()
    if op=="end": break
    if op=="key": machine.send_key(args[0])
    if op=="mouse": gesture(*map(int,args))
    if op=="shot": time.sleep(2); machine.screenshot(args[0])
    if op=="project": print(dev("xyn call project.get '{}'"))
    if op=="dev": print(dev(line[4:]))
    if op=="capture":
        dev("pw-record -P stream.capture.sink=true --rate 48000 --format s16 --channels 2 /tmp/preview135.wav >/tmp/record.log 2>&1 & echo $! >/tmp/record.pid")
        time.sleep(3)
        gesture(*map(int,args))
        print(dev("pgrep -a pw-play || true; wpctl status"))
        machine.screenshot("preview135")
        time.sleep(4)
        dev("kill -INT $(cat /tmp/record.pid)")
        time.sleep(1)
        machine.copy_from_machine("/tmp/preview135.wav")
    print("DONE",line,flush=True)
