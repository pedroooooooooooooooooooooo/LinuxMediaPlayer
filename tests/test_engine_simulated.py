import json
import queue
import socket
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch
from kplayer.engine import Engine
from kplayer.policy import Settings

class Process:
    def __init__(self,*args,**kwargs):
        self.returncode=None
        self.finished=threading.Event()
    def poll(self): return self.returncode
    def terminate(self): self.returncode=-15; self.finished.set()
    def kill(self): self.terminate()
    def wait(self,timeout=None):
        if not self.finished.wait(timeout):
            import subprocess
            raise subprocess.TimeoutExpired("simulated",timeout)
        return self.returncode

class Transport:
    def __init__(self,proc):
        self.proc=proc
        self.responses=queue.Queue()
        self.sent=[]
        self.pending=b""
        self.emit({"event":"start-file"})
    def settimeout(self,_): pass
    def connect(self,_): pass
    def close(self): pass
    def emit(self,x):
        self.responses.put((json.dumps(x)+"\n").encode())
    def sendall(self,data):
        message=json.loads(data)
        cmd=message["command"]
        self.sent.append(cmd)
        self.emit({"request_id":message["request_id"],"error":"success"})
        if cmd[0]=="observe_property":
            values={"current-vo":"gpu","video-params":{"w":1280,"h":720},"osd-dimensions":{"w":1920,"h":1080},
                    "pause":False,"hwdec-current":"vaapi","media-title":"Test"}
            self.emit({"event":"property-change","name":cmd[2],"data":values.get(cmd[2])})
            if cmd[2]=="track-list": self.emit({"event":"file-loaded"})
        elif cmd[0]=="cycle":
            self.emit({"event":"property-change","name":cmd[1],"data":True})
        elif cmd[0]=="quit":
            self.proc.returncode=0
            self.proc.finished.set()
    def recv(self,_):
        if self.pending:
            tail=self.pending
            self.pending=b""
            return tail
        try: raw=self.responses.get(timeout=.02)
        except queue.Empty: raise socket.timeout()
        # Simulate two fragments for each JSON record.
        self.pending=raw[5:]
        return raw[:5]

class SimulationTests(unittest.TestCase):
    def wait_for(self,engine,fn):
        end=time.monotonic()+4
        while time.monotonic()<end:
            try: e=engine.events.get(timeout=.1)
            except queue.Empty: continue
            if fn(e): return e
        self.fail("Expected engine event missing")

    def test_commands_fsr_fragments_and_graceful_stop(self):
        with tempfile.TemporaryDirectory() as directory:
            p=Process()
            t=Transport(p)
            root=Path(directory)
            shader=root/"FSR.glsl"
            shader.touch()
            with patch("kplayer.engine.subprocess.Popen",return_value=p), patch("kplayer.engine.socket.socket",return_value=t):
                engine=Engine("/fake/mpv",root)
                try:
                    engine.start(["movie"],Settings(fsr=True,fsr_path=str(shader)))
                    self.wait_for(engine,lambda e:e[1:]==("fsr",True))
                    engine.command("cycle","pause")
                    self.wait_for(engine,lambda e:e[1:]==("property",("pause",True)))
                    t.emit({"event":"property-change","name":"video-params","data":{"w":3840,"h":2160}})
                    self.wait_for(engine,lambda e:e[1:]==("fsr",False))
                    engine.stop()
                    self.wait_for(engine,lambda e:e[1]=="ended")
                    self.assertIn(["change-list","glsl-shaders","clr",""],t.sent)
                    self.assertIn(["quit"],t.sent)
                finally:
                    engine.stop()
                    engine.thread.join(5)
                    self.assertFalse(engine.running)

    def test_missing_executable(self):
        with patch("kplayer.engine.shutil.which",return_value=None):
            with self.assertRaisesRegex(RuntimeError,"MPV não encontrado"):
                Engine().start(["movie"],Settings())

    def test_crash_before_ipc(self):
        p=Process()
        p.returncode=7
        p.finished.set()
        with tempfile.TemporaryDirectory() as directory,patch("kplayer.engine.subprocess.Popen",return_value=p):
            engine=Engine("/fake/mpv",Path(directory))
            engine.start(["movie"],Settings())
            self.wait_for(engine,lambda e:e[1]=="error" and "7" in e[2])
            self.wait_for(engine,lambda e:e[1]=="ended")
            engine.thread.join(3)
            self.assertFalse(engine.running)
