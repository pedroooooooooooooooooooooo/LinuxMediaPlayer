#!/usr/bin/env python3
"""A process-level fake: real Unix socket, JSON messages and controlled failures."""
import json
import os
import socket
import sys
import time
from pathlib import Path

args = sys.argv[1:]
sock_path = next(x.split("=", 1)[1] for x in args if x.startswith("--input-ipc-server="))
log_path = next(x.split("=", 1)[1] for x in args if x.startswith("--log-file="))
if args[-1].endswith("crash"):
    Path(log_path).write_text("fake decoder failure")
    sys.exit(7)
if args[-1].endswith("hang"):
    time.sleep(30)
    sys.exit(0)
observed = {"media-title": "Synthetic", "current-vo":"gpu","video-params": {"w":1280,"h":720},
            "osd-dimensions": {"w":1920,"h":1080}, "time-pos":1.0,
            "duration":60.0, "hwdec-current":"vaapi", "pause":False}
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
    server.bind(sock_path)
    server.listen(1)
    conn, _ = server.accept()
    with conn, conn.makefile("rb") as inp:
        def send(x):
            # exercise fragmented socket messages
            b = (json.dumps(x) + "\n").encode()
            conn.sendall(b[:5])
            conn.sendall(b[5:])
        send({"event":"start-file"})
        for line in inp:
            msg = json.loads(line)
            command = msg["command"]
            req = msg["request_id"]
            send({"request_id":req,"error":"success"})
            if command[0] == "observe_property":
                prop = command[2]
                send({"event":"property-change","name":prop,"data":observed.get(prop)})
                if prop == "track-list":
                    send({"event":"file-loaded"})
            elif command[0] == "cycle":
                send({"event":"property-change","name":command[1],"data":True})
            elif command[0] == "quit":
                break
