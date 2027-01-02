"""Builds simple furniture and writes it as GLB, with nothing but Python.

Lengths are millimetres: x to the right, y up from the floor, z to the front.
"""

import json
import math
import random
import struct
import zlib

PX = 512  # A pattern covers one metre.


def add(a, b):
    return tuple(p + q for p, q in zip(a, b))


def sub(a, b):
    return tuple(p - q for p, q in zip(a, b))


def scale(a, s):
    return tuple(p * s for p in a)


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def unit(a):
    return scale(a, 1 / (math.hypot(*a) or 1))


def rotate(p, degrees):
    """Around x, then y, then z."""
    p = list(p)
    for axis, angle in enumerate(degrees):
        s, c = math.sin(math.radians(angle)), math.cos(math.radians(angle))
        i, j = (axis + 1) % 3, (axis + 2) % 3
        p[i], p[j] = p[i] * c - p[j] * s, p[i] * s + p[j] * c
    return tuple(p)


def oval(x, z, n=64):
    """Outline of an ellipse between two x and two z."""
    cx, cz, rx, rz = sum(x) / 2, sum(z) / 2, (x[1] - x[0]) / 2, (z[1] - z[0]) / 2
    turn = [i / n * math.tau for i in range(n)]
    return [(cx + rx * math.cos(a), cz + rz * math.sin(a)) for a in turn]


def rounded(x, z, r, n=8):
    """Outline of a rectangle with round corners of radius r."""
    corners = [(x[1] - r, z[1] - r), (x[0] + r, z[1] - r), (x[0] + r, z[0] + r), (x[1] - r, z[0] + r)]
    return [
        (cx + r * math.cos(a), cz + r * math.sin(a))
        for q, (cx, cz) in enumerate(corners)
        for a in [(q + i / n) * math.pi / 2 for i in range(n + 1)]
    ]


class Furniture:
    def __init__(self):
        self.materials = []
        self.parts = 0

    def material(self, name, color, roughness=0.6, metallic=0.0, alpha=1.0, pattern=None, contrast=0.2, glow=False):
        rgb = [int(color.lstrip("#")[i : i + 2], 16) / 255 for i in (0, 2, 4)]
        if pattern not in (None, "wood", "fabric"):
            raise ValueError(f"there is no pattern {pattern}")
        self.materials.append(
            dict(name=name, rgb=rgb, roughness=roughness, metallic=metallic, alpha=alpha,
                 pattern=pattern, contrast=contrast, glow=glow, points=[], normals=[], uvs=[], indices=[])
        )
        return self.materials[-1]

    def _mesh(self, m, points, normals, uvs, triangles):
        """Takes millimetres. Every part gets its own piece of the pattern."""
        self.parts += 1
        du, dv = self.parts * 0.377 % 1, self.parts * 0.619 % 1
        first = len(m["points"])
        m["points"] += [scale(p, 0.001) for p in points]
        m["normals"] += normals
        m["uvs"] += [(u / 1000 + du, v / 1000 + dv) for u, v in uvs]
        m["indices"] += [first + i for t in triangles for i in t]

    def box(self, m, x, y, z, round=2, turn=(0, 0, 0), grain=None):
        ends = [x, y, z]
        if any(b <= a for a, b in ends):
            raise ValueError(f"a box must end after it begins: {ends}")
        half = [(b - a) / 2 for a, b in ends]
        centre = tuple((a + b) / 2 for a, b in ends)
        along = "xyz".index(grain) if grain else half.index(max(half))
        r = min(round, *half)
        steps = 2 if r <= 5 else 6
        bend = [r * (1 - math.cos(i / steps * math.pi / 2)) for i in range(steps + 1)]
        points, normals, uvs, triangles = [], [], [], []
        for i in range(3):
            j, k = (i + 1) % 3, (i + 2) % 3
            us, vs = ([b - h for b in bend] + [h - b for b in reversed(bend)] for h in (half[j], half[k]))
            for side in (-1, 1):
                first = len(points)
                for a in us:
                    for b in vs:
                        p = [0.0] * 3
                        p[i], p[j], p[k] = side * half[i], a, b
                        core = tuple(max(r - h, min(h - r, c)) for c, h in zip(p, half))
                        flat = [0.0] * 3
                        flat[i] = side
                        n = unit(sub(p, core)) if r > 0 else tuple(flat)
                        points.append(add(centre, rotate(add(core, scale(n, r)), turn)))
                        normals.append(rotate(n, turn))
                        uvs.append((b, a) if along == k else (a, b))
                w = len(vs)
                for a in range(len(us) - 1):
                    for b in range(w - 1):
                        q = first + a * w + b
                        for s, t, u in ((q, q + w, q + w + 1), (q, q + w + 1, q + 1)):
                            triangles.append((s, t, u) if side > 0 else (s, u, t))
        self._mesh(m, points, normals, uvs, triangles)

    def rod(self, m, a, b, r, r2=None, n=32):
        r2 = r if r2 is None else r2
        axis, length = unit(sub(b, a)), math.dist(a, b)
        side = unit(cross(axis, (0, 0, 1) if abs(axis[2]) < 0.9 else (1, 0, 0)))
        other = cross(axis, side)
        points, normals, uvs, triangles = [], [], [], []
        ring = [(math.cos(i / n * math.tau), math.sin(i / n * math.tau)) for i in range(n + 1)]
        out = [add(scale(side, c), scale(other, s)) for c, s in ring]
        for i, o in enumerate(out):
            for end, radius, v in ((a, r, 0), (b, r2, length)):
                points.append(add(end, scale(o, radius)))
                normals.append(unit(add(o, scale(axis, (r - r2) / length))))
                uvs.append((v, i / n * math.tau * max(r, r2)))
        for i in range(0, 2 * n, 2):
            triangles += [(i, i + 2, i + 3), (i, i + 3, i + 1)]
        for end, radius, sign in ((a, r, -1), (b, r2, 1)):
            first = len(points)
            points += [end] + [add(end, scale(o, radius)) for o in out]
            normals += [scale(axis, sign)] * (n + 2)
            uvs += [(0, 0)] + [(c * radius, s * radius) for c, s in ring]
            for i in range(1, n + 1):
                triangles.append((first, first + i, first + i + 1) if sign > 0 else (first, first + i + 1, first + i))
        self._mesh(m, points, normals, uvs, triangles)

    def prism(self, m, outline, y, grain="x"):
        area = sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(outline, outline[1:] + outline[:1]))
        line = list(outline) if area > 0 else list(reversed(outline))
        uv = (lambda p: (p[1], p[0])) if grain == "z" else (lambda p: p)
        points, normals, uvs, triangles = [], [], [], []
        flat = fill(line)
        for height, up in ((y[0], -1), (y[1], 1)):
            first = len(points)
            points += [(px, height, pz) for px, pz in line]
            normals += [(0, up, 0)] * len(line)
            uvs += [uv(p) for p in line]
            # Anticlockwise in x and z is clockwise seen from above.
            triangles += [tuple(first + i for i in (t if up < 0 else reversed(t))) for t in flat]
        sides = [unit((b[1] - a[1], 0, a[0] - b[0])) for a, b in zip(line, line[1:] + line[:1])]
        run = 0
        for i, n in enumerate(sides):
            a, b = line[i], line[(i + 1) % len(line)]
            first = len(points)
            for p, near, u in ((a, sides[i - 1], run), (b, sides[(i + 1) % len(line)], run + math.dist(a, b))):
                # Shallow corners belong to a curve and are shown smooth.
                soft = sum(c * d for c, d in zip(n, near)) > 0.85
                for height in y:
                    points.append((p[0], height, p[1]))
                    normals.append(unit(add(n, near)) if soft else n)
                    uvs.append((u, height))
            run += math.dist(a, b)
            triangles += [(first, first + 1, first + 3), (first, first + 3, first + 2)]
        self._mesh(m, points, normals, uvs, triangles)

    def save(self, path, size):
        """Writes a GLB. `size` is the width, depth and height it must have."""
        used = [m for m in self.materials if m["points"]]
        every = [p for m in used for p in m["points"]]
        if not every:
            raise ValueError("there is nothing to save")
        w, h, d = ((max(p[i] for p in every) - min(p[i] for p in every)) * 1000 for i in range(3))
        if any(abs(a - b) > 5 for a, b in zip((w, d, h), size)):
            raise SystemExit(f"it is {w:.0f} x {d:.0f} x {h:.0f} mm (w x d x h) but should be {size}")
        data = glb(used)
        with open(path, "wb") as f:
            f.write(data)
        count = sum(len(m["indices"]) for m in used) // 3
        print(f"{path}: {w:.0f} x {d:.0f} x {h:.0f} mm (w x d x h), {count} triangles, {len(data) // 1024} kB")


def fill(line):
    """Cuts an anticlockwise outline into triangles, ear by ear."""
    def turn(a, b, c):
        return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])

    left, triangles = list(range(len(line))), []
    while len(left) > 3:
        for i in range(len(left)):
            t = left[i - 1], left[i], left[(i + 1) % len(left)]
            a, b, c = (line[j] for j in t)
            others = (line[j] for j in left if j not in t)
            if turn(a, b, c) > 0 and not any(
                turn(a, b, p) >= 0 and turn(b, c, p) >= 0 and turn(c, a, p) >= 0 for p in others
            ):
                triangles.append(t)
                del left[i]
                break
        else:
            raise ValueError("the outline crosses itself or has points on a straight line")
    return triangles + [tuple(left)]


def noise(nx, ny, seed):
    """Smooth noise from 0 to 1 that repeats after a metre, with nx by ny cells."""
    rng = random.Random(seed)
    grid = [[rng.random() for _ in range(nx)] for _ in range(ny)]

    def cells(n):
        for i in range(PX):
            at = i * n / PX
            f = at % 1
            yield int(at), (int(at) + 1) % n, f * f * (3 - 2 * f)

    columns = list(cells(nx))
    rows = [[g[a] + (g[b] - g[a]) * f for a, b, f in columns] for g in grid]
    return [[p + (q - p) * f for p, q in zip(rows[a], rows[b])] for a, b, f in cells(ny)]


def picture(m):
    """The pattern as PNG. On average it has the colour of the material."""
    if m["pattern"] == "wood":  # The grain runs along u.
        wave, fine, fibre = noise(2, 7, 1), noise(12, 200, 2), noise(40, 256, 3)
        value = [
            [0.5 * math.sin((y / PX * 24 + wave[y][x] * 5) * math.tau) * 0.5 + fine[y][x] + 0.6 * fibre[y][x]
             for x in range(PX)]
            for y in range(PX)
        ]
    else:
        fine, blur = noise(256, 256, 1), noise(60, 60, 2)
        value = [[fine[y][x] + 0.4 * blur[y][x] for x in range(PX)] for y in range(PX)]
    mean = sum(map(sum, value)) / PX**2
    rows = bytearray()
    for row in value:
        rows.append(0)
        for v in row:
            k = 255 * (1 + (v - mean) * m["contrast"])
            rows += bytes(max(0, min(255, int(c * k + 0.5))) for c in m["rgb"])

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", PX, PX, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")


def glb(materials):
    blob, views, accessors = bytearray(), [], []

    def view(data, **more):
        blob.extend(b"\0" * (-len(blob) % 4))
        views.append(dict(buffer=0, byteOffset=len(blob), byteLength=len(data), **more))
        blob.extend(data)
        return len(views) - 1

    def floats(rows, **more):
        n = len(rows[0])
        data = struct.pack(f"<{n * len(rows)}f", *(v for r in rows for v in r))
        accessors.append(dict(bufferView=view(data, target=34962), componentType=5126, count=len(rows), type=f"VEC{n}", **more))
        return len(accessors) - 1

    doc = dict(asset=dict(version="2.0", generator="Roomio furniture-from-url"), scene=0)
    doc.update(nodes=[], meshes=[], materials=[])
    images = []
    for i, m in enumerate(materials):
        linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in m["rgb"]]
        pbr = dict(baseColorFactor=linear + [m["alpha"]], roughnessFactor=m["roughness"], metallicFactor=m["metallic"])
        if m["pattern"]:
            pbr["baseColorFactor"] = [1, 1, 1, m["alpha"]]
            pbr["baseColorTexture"] = dict(index=len(images))
            images.append(dict(bufferView=view(picture(m)), mimeType="image/png"))
        material = dict(name=m["name"], pbrMetallicRoughness=pbr)
        if m["alpha"] < 1:
            material["alphaMode"] = "BLEND"
        if m["glow"]:
            material["emissiveFactor"] = [1.0, 0.89, 0.78]
        points = m["points"]
        attributes = dict(
            POSITION=floats(points, min=[min(p[k] for p in points) for k in range(3)], max=[max(p[k] for p in points) for k in range(3)]),
            NORMAL=floats(m["normals"]),
            TEXCOORD_0=floats(m["uvs"]),
        )
        indices = view(struct.pack(f"<{len(m['indices'])}I", *m["indices"]), target=34963)
        accessors.append(dict(bufferView=indices, componentType=5125, count=len(m["indices"]), type="SCALAR"))
        doc["materials"].append(material)
        doc["meshes"].append(dict(primitives=[dict(attributes=attributes, indices=len(accessors) - 1, material=i)]))
        doc["nodes"].append(dict(name=m["name"], mesh=i))
    if images:
        doc.update(images=images, samplers=[dict(wrapS=10497, wrapT=10497)])
        doc["textures"] = [dict(source=i, sampler=0) for i in range(len(images))]
    blob.extend(b"\0" * (-len(blob) % 4))
    doc.update(scenes=[dict(nodes=list(range(len(materials))))], accessors=accessors, bufferViews=views, buffers=[dict(byteLength=len(blob))])
    text = json.dumps(doc).encode()
    text += b" " * (-len(text) % 4)
    total = 12 + 8 + len(text) + 8 + len(blob)
    return struct.pack("<4sIII4s", b"glTF", 2, total, len(text), b"JSON") + text + struct.pack("<I4s", len(blob), b"BIN\0") + blob
