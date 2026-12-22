import argparse
import sys
from . import __version__

def main():
    parser = argparse.ArgumentParser(prog="kplayer", description="K Player — controlador MPV e central de streaming.")
    parser.add_argument("--version", action="version", version=__version__)
    parser.add_argument("--self-test", action="store_true", help="Verifica os módulos, sem abrir interface.")
    parser.add_argument("media", nargs="*")
    args = parser.parse_args()
    if args.self_test:
        from .policy import Settings, mpv_args
        from .engine import Engine
        from .diagnostics import report
        assert "--config-dir=/tmp" in mpv_args("mpv", "/tmp/socket", "/tmp/log", Settings(), ["test"], "/tmp/watch")
        print("K Player:", __version__, "núcleo OK")
        return 0
    import tkinter as tk
    from .ui import App
    try:
        root = tk.Tk()
    except tk.TclError as exc:
        print("Não foi possível abrir a interface:", exc, file=sys.stderr)
        return 1
    App(root, args.media)
    root.mainloop()
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
