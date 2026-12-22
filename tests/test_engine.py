import queue
import socket
import tempfile
import time
import unittest
from pathlib import Path
from kplayer.engine import Engine
from kplayer.policy import Settings

FAKE=str(Path(__file__).with_name("fake_mpv.py").resolve())

def sockets_available():
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM):
            return True
    except OSError:
        return False

@unittest.skipUnless(sockets_available(), "IPC Unix indisponível neste ambiente")
class EngineTests(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.state=Path(self.temp.name)
        self.engine=Engine(FAKE,self.state)

    def tearDown(self):
        self.engine.stop()
        if self.engine.thread:
            self.engine.thread.join(5)
            self.assertFalse(self.engine.running)
        self.temp.cleanup()

    def until(self, predicate, timeout=5):
        end=time.monotonic()+timeout
        items=[]
        while time.monotonic()<end:
            try: item=self.engine.events.get(timeout=0.1)
            except queue.Empty: continue
            items.append(item)
            if predicate(item): return item
        self.fail(f"Missing event; got {items}")

    def test_play_control_and_exit(self):
        gen=self.engine.start(["test"],Settings())
        self.until(lambda e:e[1]=="loaded")
        self.assertTrue(self.engine.command("cycle","pause"))
        self.until(lambda e:e[1:] == ("property",("pause",True)))
        self.engine.stop()
        self.until(lambda e:e[:2]==(gen,"ended"))
        self.engine.thread.join(3)
        self.assertFalse(self.engine.running)
        new=self.engine.start(["test"],Settings())
        self.assertGreater(new,gen)
        self.until(lambda e:e[:2]==(new,"ready"))

    def test_fsr_applied(self):
        shader=self.state/"shader.glsl"; shader.touch()
        self.engine.start(["test"],Settings(fsr=True,fsr_path=str(shader)))
        self.until(lambda e:e[1:]==("fsr",True))

    def test_crash_does_not_take_down_controller(self):
        self.engine.start(["crash"],Settings())
        msg=self.until(lambda e:e[1]=="error")
        self.assertIn("fake decoder failure",msg[2])
        self.until(lambda e:e[1]=="ended")
        self.engine.thread.join(3)
        self.engine.start(["test"],Settings(profile="compat"))
        self.until(lambda e:e[1]=="ready")

    def test_stop_before_socket(self):
        self.engine.start(["hang"],Settings())
        time.sleep(.15)
        self.engine.stop()
        self.until(lambda e:e[1]=="ended")
        self.engine.thread.join(3)
        self.assertFalse(self.engine.running)
