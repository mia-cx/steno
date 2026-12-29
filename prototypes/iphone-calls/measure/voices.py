"""Makes a conversation with the Mac's own voices, and the answers to check against."""
import json, subprocess, sys, wave
voices, turns, name = json.load(open(sys.argv[1]))
out, truth, at = b"", [], 0.0
for who, text in turns:
    subprocess.run(["say", "-v", voices[who], "-o", "t.wav", "--data-format=LEI16@16000", text], check=True)
    w = wave.open("t.wav"); pcm = w.readframes(w.getnframes()); dur = len(pcm)/32000
    truth.append({"speaker": who, "start": at, "end": at+dur, "text": text}); gap = b"\0\0"*int(16000*0.35)
    out += pcm + gap; at += dur + 0.35
w = wave.open(name+".wav", "wb"); w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(out); w.close()
json.dump(truth, open(name+".json","w"), indent=1); print(name, round(at,1), "s")
