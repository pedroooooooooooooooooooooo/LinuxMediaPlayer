#!/usr/bin/env python3
"""Test the FFmpeg filter graph represented by src/config.rs independently of libmpv."""
import re
import subprocess
import unittest
from pathlib import Path

SOURCE = (Path(__file__).resolve().parents[1] / "src/config.rs").read_text()
FREQUENCIES = [int(x.strip()) for x in re.search(r"let frequencies = \[([^]]+)\]", SOURCE).group(1).split(",")]
RESAMPLE = int(re.search(r"lavfi=\[aresample=(\d+),", SOURCE).group(1))

class AudioFilters(unittest.TestCase):
    def test_eq_with_normalization_and_gain_at_various_sample_rates(self):
        self.assertEqual(len(FREQUENCIES), 10)
        gains = [-12, 12, -6, 6, -3, 3, 0, 9, -9, 4]
        chain = ",".join([f"aresample={RESAMPLE}",
            *[f"equalizer=f={f}:width_type=o:width=1:g={g}" for f,g in zip(FREQUENCIES,gains)],
            "dynaudnorm", "volume=-3dB"])
        for rate in (8000,16000,22050,32000,44100,48000,96000,192000):
            with self.subTest(source_rate=rate):
                p = subprocess.run(["ffmpeg","-hide_banner","-v","warning",
                    "-f","lavfi","-i",f"sine=frequency=500:sample_rate={rate}:duration=0.5",
                    "-af",chain,"-f","null","-"],capture_output=True,text=True,timeout=30)
                self.assertEqual(p.returncode,0,p.stderr)
                self.assertEqual(p.stderr.strip(),"",p.stderr)

if __name__ == "__main__":
    unittest.main(verbosity=2)
