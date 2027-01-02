"""Prints the average colour of a part of a picture. Needs ffmpeg.

usage: color.py PICTURE X,Y,WIDTH,HEIGHT...
"""

import subprocess
import sys

if len(sys.argv) < 3:
    sys.exit(__doc__)
for area in sys.argv[2:]:
    x, y, w, h = (int(v) for v in area.split(","))
    command = ["ffmpeg", "-v", "error", "-i", sys.argv[1], "-frames:v", "1"]
    command += ["-vf", f"format=rgb24,crop={w}:{h}:{x}:{y}:exact=1", "-f", "rawvideo", "-"]
    px = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout
    print(area, "#" + "".join(f"{round(sum(px[c::3]) / (len(px) // 3)):02x}" for c in range(3)))
