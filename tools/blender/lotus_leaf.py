# The lotus leaf of the contributor disc, built from code: round with its notch, the rim turned up
# a little, veins running out from the middle, the blade gently waved. Lies flat, facing +Z, about
# 2 units across. Writes lotus-leaf.obj; with --preview it also lays leaves and lotus.obj flowers out
# on the disc's top and bottom bands, as the app does, and renders them from above (pond.png).
# Run after lotus.py: /Applications/Blender.app/Contents/MacOS/Blender -b -P tools/blender/lotus_leaf.py -- src-tauri/assets/thanks [--preview] [seed]
import bpy, bmesh, math, sys, os, random
from mathutils import Vector, Matrix

args = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
plain = [a for a in args if not a.startswith("--")]
out_dir = os.path.abspath(plain[0] if plain else ".")
seed = plain[1] if len(plain) > 1 else "seed"
preview = "--preview" in args
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene

NOTCH = math.radians(26)   # the cut from the rim to the middle


def leaf_mesh(name, rings=14, segs=64):
    bm = bmesh.new()
    grid = []
    for i in range(rings + 1):
        r = 0.04 + 0.96 * i / rings
        row = []
        for j in range(segs + 1):
            # From one side of the notch round to the other.
            t = NOTCH / 2 + (math.tau - NOTCH) * j / segs
            # The two lobes either side of the notch come to soft points.
            reach = r * (1 - 0.06 * math.exp(-((t - NOTCH / 2) / 0.35) ** 2) - 0.06 * math.exp(-((t - (math.tau - NOTCH / 2)) / 0.35) ** 2))
            x, y = reach * math.cos(t), reach * math.sin(t)
            # Dished: the rim lifts; the blade waves; the veins stand a hair proud.
            z = 0.07 * r ** 3 + 0.018 * math.sin(t * 7 + 1.3) * r ** 2
            vein = (t * 11 / math.tau) % 1.0
            z += 0.008 * math.exp(-((vein - 0.5) / 0.06) ** 2) * (0.3 + r)
            row.append(bm.verts.new((x, y, z)))
        grid.append(row)
    for i in range(rings):
        for j in range(segs):
            bm.faces.new((grid[i][j], grid[i][j + 1], grid[i + 1][j + 1], grid[i + 1][j]))
    # Close the middle.
    centre = bm.verts.new((0, 0, 0.004))
    for j in range(segs):
        bm.faces.new((centre, grid[0][j + 1], grid[0][j]))
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    scene.collection.objects.link(obj)
    sol = obj.modifiers.new("thick", 'SOLIDIFY')
    sol.thickness = 0.02
    sol.offset = -1
    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)
    bpy.ops.object.convert(target='MESH')
    bpy.ops.object.shade_smooth()
    return obj


pad = leaf_mesh("pad")
print("PAD_TRIS", sum(len(p.vertices) - 2 for p in pad.data.polygons))
for o in scene.objects:
    o.select_set(o == pad)
bpy.ops.wm.obj_export(filepath=os.path.join(out_dir, "lotus-leaf.obj"), export_selected_objects=True,
                      forward_axis='Y', up_axis='Z', export_materials=False, export_uv=False,
                      export_triangulated_mesh=True)

# ---- The look on the disc: leaves and flowers, big and small, on the top and bottom bands ----
if not preview:
    print("PAD_DONE")
    sys.exit(0)
bpy.ops.wm.obj_import(filepath=os.path.join(out_dir, "lotus.obj"), forward_axis='Y', up_axis='Z')
flower = bpy.context.selected_objects[0]
lilac = bpy.data.materials.new("flower"); lilac.use_nodes = True
lilac.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.93, 0.9, 1.0, 1)
lilac.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.35
green = bpy.data.materials.new("leaf"); green.use_nodes = True
green.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.42, 0.40, 0.55, 1)
green.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.5
flower.data.materials.append(lilac)
pad.data.materials.append(green)

rnd = random.Random(seed)
ZONE_IN, ZONE_OUT, HALF = 38.5, 57.9, 33.0   # mm and degrees, as the mock-up has them


def place(obj, r, a_deg, size_mm, z_mm, spin):
    o = obj.copy()
    o.data = obj.data
    scene.collection.objects.link(o)
    a = math.radians(a_deg)
    o.location = (r * math.sin(a), r * math.cos(a), z_mm)
    o.scale = (size_mm / 2,) * 3
    o.rotation_euler = (0, 0, spin)
    return o


POND_IN = ZONE_IN   # the words lie over the pond, on the band's middle


def xy(r, a_deg):
    a = math.radians(a_deg)
    return r * math.sin(a), r * math.cos(a)


for base in (0, 180):
    taken = []   # (x, y, radius) of every leaf and flower, to keep the small ones apart

    def clear(r, a, size, slack=0.9):
        x, y = xy(r, a)
        return all(math.hypot(x - tx, y - ty) > (size / 2 + tr) * slack for tx, ty, tr in taken)

    # The centre of the picture: one big flower in the middle of the band, on a big leaf.
    # The band is only ZONE_OUT - POND_IN deep: everything keeps inside it, the rim most of all.
    big = rnd.uniform(15.5, 16.5)
    rm = (POND_IN + ZONE_OUT) / 2 + rnd.uniform(-0.6, 0.6)
    am = base + rnd.uniform(-4, 4)
    lx, ly = xy(rm, am)
    off = rnd.uniform(0, math.tau)
    place(pad, rm - 0.8, am + math.sin(off) * 2.5, big * 1.2, 0.0, rnd.uniform(0, math.tau))
    place(flower, rm, am, big, 1.4, rnd.uniform(0, math.tau))
    taken.append((lx, ly, big * 0.62))
    # Leaves round it, big and small, leaving the middle to the flower.
    for size in sorted((rnd.uniform(6, 11.5) for _ in range(6)), reverse=True):
        for _try in range(80):
            r = rnd.uniform(POND_IN + size * 0.5, ZONE_OUT - size * 0.52)
            a = base + rnd.uniform(-HALF + 4, HALF - 4)
            if clear(r, a, size, 0.8):
                break
        else:
            continue
        x, y = xy(r, a)
        taken.append((x, y, size / 2))
        place(pad, r, a, size, rnd.uniform(0, 0.25), rnd.uniform(0, math.tau))
    # Small flowers, some resting on a leaf's edge, some on the water.
    for _ in range(rnd.randint(3, 4)):
        size = rnd.uniform(4.0, 6.0)
        for _try in range(80):
            r = rnd.uniform(POND_IN + size * 0.6, ZONE_OUT - size * 0.6)
            a = base + rnd.uniform(-HALF + 3, HALF - 3)
            x, y = xy(r, a)
            if math.hypot(x - lx, y - ly) > big * 0.62 + size * 0.6:
                break
        place(flower, r, a, size, 0.9, rnd.uniform(0, math.tau))
pad.hide_render = True
flower.hide_render = True

world = bpy.data.worlds.new("w"); scene.world = world; world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.5, 0.5, 0.6, 1)
world.node_tree.nodes["Background"].inputs[1].default_value = 0.6
sun = bpy.data.objects.new("sun", bpy.data.lights.new("sun", 'SUN'))
sun.data.energy = 3.2; sun.data.angle = math.radians(20)
# From the right, as the disc is lit.
sun.rotation_euler = (math.radians(55), 0, math.radians(90))
scene.collection.objects.link(sun)
cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
cam.data.type = 'ORTHO'; cam.data.ortho_scale = 124   # the mock-up spans 124 mm
cam.location = (0, 0, 200)
scene.collection.objects.link(cam); scene.camera = cam
scene.render.engine = 'BLENDER_EEVEE'
scene.render.resolution_x = scene.render.resolution_y = 1280
scene.render.film_transparent = True
scene.render.filepath = os.path.join(out_dir, "pond.png")
bpy.ops.render.render(write_still=True)
print("POND_DONE")
