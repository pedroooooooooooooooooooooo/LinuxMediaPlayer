import json
import tempfile
import unittest
from pathlib import Path
from kplayer.policy import *

class PolicyTests(unittest.TestCase):
    def test_profiles(self):
        for profile in PROFILES:
            with self.subTest(profile=profile):
                args = mpv_args("mpv", "/tmp/private/ipc", "/tmp/private/log", Settings(profile=profile), ["/file"], "/watch")
                self.assertIn("--config-dir=/tmp/private", args)
                self.assertIn("--hwdec=" + ("no" if profile=="compat" else "auto-safe"), args)
                self.assertEqual(args[-2:], ["--", "/file"])
                self.assertIn("--audio-spdif=", args)
                self.assertIn("--vo=gpu,x11,", args)
                self.assertNotIn("--no-config", args) # resume configs must remain enabled
                self.assertIn("--watch-later-options=start", args)

    def test_audio(self):
        for profile,codecs in PASSTHROUGH.items():
            args = mpv_args("mpv", "/ipc","/log",Settings(audio=profile),["/file"],"/watch")
            self.assertIn("--audio-spdif="+codecs,args)
            self.assertIn("--audio-device=auto", args)
            if profile == "pcm51": self.assertIn("--audio-channels=5.1,stereo",args)
        self.assertIn("--audio-device=alsa/hdmi:CARD=HDMI",mpv_args("mpv","/ipc","/log",Settings(audio_device="alsa/hdmi:CARD=HDMI"),["/file"],"/watch"))

    def test_fsr(self):
        s = Settings(fsr=True)
        for w,h,vw,vh,expected in [(1280,720,1920,1080,True),(1920,1080,3840,2160,False),
            (1920,800,3840,2160,False),(3840,2160,7680,4320,False),(7680,4320,8000,5000,False),
            (720,1280,1080,1920,True),(1280,720,1280,720,False),(0,0,1920,1080,False)]:
            with self.subTest(w=w,h=h):
                self.assertEqual(fsr_allowed({"w":w,"h":h},{"w":vw,"h":vh},s),expected)
        v={"w":1280,"h":720}; o={"w":1920,"h":1080}
        self.assertFalse(fsr_allowed(v,{**o,"ml":700},s))
        self.assertFalse(fsr_allowed(v,o,s,True))
        self.assertFalse(fsr_allowed(v,o,Settings(profile="light",fsr=True)))
        self.assertFalse(fsr_allowed(v,o,Settings()))
        self.assertFalse(fsr_allowed(None, o, s))

    def test_settings_corrupt_and_roundtrip(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"settings.json"
            self.assertEqual(load_settings(p),Settings())
            p.write_text('{"profile": [], "audio": [], "fsr":"yes","fullscreen":true}')
            s=load_settings(p)
            self.assertEqual(s.profile,"auto")
            self.assertEqual(s.audio,"pcm")
            self.assertFalse(s.fsr)
            self.assertTrue(s.fullscreen)
            save_settings(Settings(audio="hdmi",fullscreen=True), p)
            self.assertEqual(load_settings(p),Settings(audio="hdmi",fullscreen=True))
            self.assertEqual(p.stat().st_mode & 0o777,0o600)
            p.write_text("invalid")
            self.assertEqual(load_settings(p),Settings())

    def test_sources(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"--foo é.mp4"
            p.touch()
            self.assertEqual(media_source(str(p)),str(p.resolve()))
            shader=Path(d)/"test.glsl"
            shader.touch()
            self.assertEqual(shader_file(str(shader)),str(shader.resolve()))
            bad=Path(d)/"a:b.glsl"; bad.touch()
            self.assertIsNone(shader_file(str(bad)))
        for u in ["file:///etc/passwd","ftp://host/x","https://","https://u:p@x/a","https://ok/\n"]:
            with self.subTest(u=u), self.assertRaises(ValueError): media_source(u)
        self.assertEqual(media_source("https://example.com/film.m3u8"),"https://example.com/film.m3u8")

    def test_service_urls(self):
        self.assertEqual(len(SERVICES),8)
        self.assertTrue(all(u.startswith("https://") for u in SERVICES.values()))
