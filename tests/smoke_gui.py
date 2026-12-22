"""Open every page in an X server, exercise settings and close."""
import os
import tempfile
import tkinter as tk
from kplayer.ui import App

with tempfile.TemporaryDirectory() as d:
    os.environ["XDG_CONFIG_HOME"]=d
    root=tk.Tk()
    app=App(root)
    for tab in app.tabs.tabs():
        app.tabs.select(tab)
        root.update_idletasks()
        root.update()
    assert app.save()
    app.close()
