"""Builds assets/lines.bin, the map lines compiled into the app.

    python3 build_lines.py counties-10m.json ne_10m_roads.geojson ../assets/lines.bin

counties-10m.json: npm package us-atlas 3 (US Census Bureau boundaries)
ne_10m_roads.geojson: github.com/nvkelso/natural-earth-vector (public domain)

Record: layer u8 (0 state, 1 county, 2 highway), id u32 (county FIPS),
count u32, then count * (lat i32, lon i32) in 1/10000 degree. Little endian.
"""
import json, struct, sys

counties, roads, out = sys.argv[1:4]
topo = json.load(open(counties))
(sx, sy), (tx, ty) = topo["transform"]["scale"], topo["transform"]["translate"]

arcs = []
for arc in topo["arcs"]:
    x = y = 0
    points = []
    for dx, dy in arc:
        x, y = x + dx, y + dy
        points.append((y * sy + ty, x * sx + tx))
    arcs.append(points)

def ring(indexes):
    points = []
    for i in indexes:
        part = arcs[i] if i >= 0 else arcs[~i][::-1]
        points += part if not points else part[1:]
    return points

records = []
for layer, name in ((1, "counties"), (0, "states")):
    for g in topo["objects"][name]["geometries"]:
        if g["type"] == "Polygon":
            polygons = [g["arcs"]]
        elif g["type"] == "MultiPolygon":
            polygons = g["arcs"]
        else:
            continue
        for polygon in polygons:
            records.append((layer, int(g["id"]), ring(polygon[0])))

for f in json.load(open(roads))["features"]:
    p = f["properties"]
    if p.get("sov_a3") != "USA" or p.get("type") not in ("Major Highway", "Beltway"):
        continue
    g = f["geometry"]
    for line in [g["coordinates"]] if g["type"] == "LineString" else g["coordinates"]:
        records.append((2, 0, [(lat, lon) for lon, lat, *_ in line]))

with open(out, "wb") as f:
    for layer, ident, points in records:
        f.write(struct.pack("<BII", layer, ident, len(points)))
        for lat, lon in points:
            f.write(struct.pack("<ii", round(lat * 1e4), round(lon * 1e4)))
for layer in (0, 1, 2):
    chosen = [r for r in records if r[0] == layer]
    print(layer, len(chosen), "lines", sum(len(r[2]) for r in chosen), "points")
