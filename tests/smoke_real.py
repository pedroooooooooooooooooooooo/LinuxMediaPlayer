"""Run with: xvfb-run -a python3 -m tests.smoke_real — requires MPV and FFmpeg."""
import queue
import subprocess
import tempfile
import time
from pathlib import Path
from kplayer.engine import Engine
from kplayer.policy import Settings

def wait_for(engine, condition, seconds=15):
    deadline=time.monotonic()+seconds
    events=[]
    while time.monotonic()<deadline:
        try: event=engine.events.get(timeout=.2)
        except queue.Empty: continue
        events.append(event)
        if event[1]=="error": raise AssertionError(event[2])
        if condition(event): return event
    raise AssertionError(events)

with tempfile.TemporaryDirectory() as d:
    root=Path(d)
    media=root/"smoke.mp4"
    subprocess.run(["ffmpeg","-hide_banner","-loglevel","error","-y","-f","lavfi",
                    "-i","testsrc2=size=320x180:rate=24","-t","15","-c:v","mpeg4",str(media)],check=True)
    for profile in ("compat","auto"):
        engine=Engine(state_dir=root/profile)
        try:
            engine.start([str(media)], Settings(profile=profile,resume=False))
            wait_for(engine, lambda x:x[1]=="loaded" or (x[1]=="property" and x[2][0]=="time-pos" and x[2][1] is not None))
            engine.command("set_property","pause",True)
            wait_for(engine, lambda x:x[1:]==("property",("pause",True)))
            engine.stop()
            wait_for(engine, lambda x:x[1]=="ended")
        finally:
            engine.stop()
            if engine.thread: engine.thread.join(5)
            assert not engine.running
print("MPV: perfis compatibilidade e automático reproduziram, aceitaram pausa e encerraram.")
