#!/usr/bin/python3
"""Fine backlight steps, followed by software dimming below the panel minimum."""
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys

DEVICE = "intel_backlight"
BACKLIGHT = Path("/sys/class/backlight") / DEVICE
STATE = Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "hypr/brightness"
STATE.mkdir(parents=True, exist_ok=True)
SHADER = STATE / "dim.glsl"
NIGHT = "/usr/share/hyprshade/shaders/blue-light-filter.glsl"
PLAIN = """#version 300 es
precision highp float;
in vec2 v_texcoord;
uniform sampler2D tex;
out vec4 fragColor;
void main() { fragColor = texture(tex, v_texcoord); }
"""


def run(*args):
    return subprocess.check_output(args, text=True).strip()


def apply(factor, base):
    path = base
    if factor < 1:
        source = Path(base).read_text() if base else PLAIN
        # GLSL ES requires #version first, even before the stock shader's comments.
        version = re.search(r"^#version[^\n]*\n", source, re.MULTILINE)
        if version:
            source = version.group(0) + source[:version.start()] + source[version.end():]
        output = re.search(r"out\s+vec4\s+(\w+)\s*;", source)
        color = output.group(1) if output else "gl_FragColor"
        source, count = re.subn(r"void\s+main\s*\(\s*\)", "void original_main()", source, count=1)
        if count != 1:
            raise RuntimeError("Cannot combine the current shader with dimming")
        source += f"\nvoid main() {{ original_main(); {color}.rgb *= {factor:.2f}; }}\n"
        temporary = SHADER.with_suffix(".tmp")
        temporary.write_text(source)
        temporary.replace(SHADER)
        path = str(SHADER)
    # JSON string quoting is also valid for these filesystem paths in Lua.
    reply = run("hyprctl", "eval", "hl.config({ decoration = { screen_shader = " + json.dumps(path) + " } })")
    if reply and reply != "ok":
        raise RuntimeError(reply)
    (STATE / "state.json").write_text(json.dumps({"factor": factor, "base": base}))
    (STATE / "shader-path").write_text(path + "\n")


def main(action):
    with (STATE / "lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        try:
            state = json.loads((STATE / "state.json").read_text())
        except (FileNotFoundError, ValueError):
            state = {"factor": 1.0, "base": ""}
        factor, base = state["factor"], state["base"]
        current_shader = json.loads(run("hyprctl", "-j", "getoption", "decoration:screen_shader"))["str"]
        if current_shader != str(SHADER):
            factor = 1.0
            base = "" if current_shader in ("", "[[EMPTY]]") else current_shader
        maximum = int((BACKLIGHT / "max_brightness").read_text())
        current = int((BACKLIGHT / "brightness").read_text())
        target = current
        # Keep the usual 2% steps, with several smaller steps near darkness.
        levels = sorted({1, *(max(1, round(maximum * p / 100)) for p in (0.1, 0.2, 0.5, 1, *range(2, 101, 2)))})
        if action == "down":
            if current <= 1 or factor < 1:
                factor = max(0.1, round(factor - 0.1, 2))
            else:
                target = max((v for v in levels if v < current), default=1)
        elif action == "up":
            if factor < 1:
                factor = min(1.0, round(factor + 0.1, 2))
            else:
                target = min((v for v in levels if v > current), default=maximum)
        elif action == "reset":
            factor = 1.0
            target = max(current, round(maximum * 0.1))
        elif action == "night":
            base = "" if base == NIGHT else NIGHT
        else:
            raise ValueError("Use up, down, reset, or night")
        # Removing dimming before raising the backlight avoids a stale dark shader.
        apply(factor, base)
        if target != current:
            run("brightnessctl", "-q", "-d", DEVICE, "set", str(target))
        if action == "night":
            subprocess.run(["notify-send", "-a", "System", "Night Mode", "Enabled" if base else "Disabled"], check=False)
        else:
            percent = target * 100 / maximum
            label = f"Night dim: {round(factor * 100)}%" if factor < 1 else ("<0.1%" if percent < 0.1 else f"{percent:.1f}%")
            subprocess.run([str(Path(__file__).with_name("brightness_osd.sh")), label], check=False)


if __name__ == "__main__":
    try:
        main(sys.argv[1])
    except (OSError, ValueError, KeyError, IndexError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Brightness: {error}", file=sys.stderr)
        sys.exit(1)
