"""Measure the left channel of pw-record's 48 kHz stereo monitor capture."""
import array, math, sys, wave
with wave.open(sys.argv[1], "rb") as w:
    print(w.getparams())
    assert (w.getframerate(),w.getnchannels(),w.getsampwidth()) == (48000,2,2)
    samples = array.array("h",w.readframes(w.getnframes()))[::2]
    if sys.byteorder == "big":
        samples.byteswap()
def stats(s):
    rms = math.sqrt(sum(x*x for x in s)/len(s))/32768
    hz = sum(a<=0<b for a,b in zip(s,s[1:]))*48000/len(s)
    return rms,hz
seconds = [stats(samples[i:i+48000]) for i in range(0,len(samples)-47999,48000)]
for i,(rms,hz) in enumerate(seconds):
    print(f"{i}-{i+1}s RMS {rms:.6f}, positive zero crossings/s {hz:.1f}")
print("Full capture RMS %.6f" % stats(samples)[0])
assert seconds[0][0]<0.001
assert sum(r>0.01 and abs(f-1000)<20 for r,f in seconds)>=2
