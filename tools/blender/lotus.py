# The lotus flower of the contributor disc, built in Blender from code so it can be made again:
# two rings of cupped petals, a domed heart ringed with stamens. Faces +Z (towards the viewer, as
# the designer has it), about 2 units across. Writes lotus.obj, and with --preview two renders.
# Run: /Applications/Blender.app/Contents/MacOS/Blender -b -P tools/blender/lotus.py -- src-tauri/assets/thanks [--preview]
import bpy, bmesh, math, sys, os
from mathutils import Vector, Matrix

args = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
out_dir = os.path.abspath(next((a for a in args if not a.startswith("--")), "."))
preview = "--preview" in args
os.makedirs(out_dir, exist_ok=True)

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene


def petal(bm, length, width, cup, lift, curl, notch, rot_deg, tilt_deg, z0, nu=18, nv=8):
    """One petal as a grid: u from the base to the tip, v across. Cupped across (edges up),
    lifted towards the tip, curled back at the very tip, with a heart notch."""
    verts = []
    for i in range(nu + 1):
        u = i / nu
        # Narrow at the base, widest past the middle, rounded at the tip.
        # An oval, widest a little past the middle, coming to a soft round tip.
        w = width * math.sin(math.pi * min(1.0, 0.06 + u * 0.94)) ** 0.7 * (0.55 + 0.45 * math.sin(math.pi * u * 0.85))
        row = []
        for j in range(nv + 1):
            v = j / nv * 2 - 1
            x = u * length
            # The notch: the middle of the tip held back.
            x -= notch * length * (u ** 12) * math.exp(-v * v * 30)
            y = v * w
            z = lift * u * u + cup * (v * v) * (0.3 + u) - curl * max(0.0, u - 0.75) ** 2 * 10
            # A faint ripple along the edge, so it does not look stamped.
            z += 0.012 * math.sin(v * 9 + u * 7) * u
            row.append(Vector((x, y, z)))
        verts.append(row)
    m = Matrix.Rotation(math.radians(rot_deg), 4, 'Z') @ Matrix.Rotation(math.radians(-tilt_deg), 4, 'Y')
    made = [[bm.verts.new(m @ p + Vector((0, 0, z0))) for p in row] for row in verts]
    for i in range(nu):
        for j in range(nv):
            bm.faces.new((made[i][j], made[i + 1][j], made[i + 1][j + 1], made[i][j + 1]))


bm = bmesh.new()
# Outer ring: six broad petals, opening wide.
for k in range(6):
    petal(bm, length=1.0, width=0.34, cup=0.08, lift=0.16, curl=0.04, notch=0.03,
          rot_deg=k * 60 + 8, tilt_deg=10, z0=0.0)
# Inner ring: five smaller petals between them, standing up more.
for k in range(5):
    petal(bm, length=0.62, width=0.24, cup=0.09, lift=0.14, curl=0.03, notch=0.025,
          rot_deg=k * 72 + 38, tilt_deg=16, z0=0.06)
mesh = bpy.data.meshes.new("petals")
bm.to_mesh(mesh)
bm.free()
petals = bpy.data.objects.new("petals", mesh)
scene.collection.objects.link(petals)
# A little thickness, so every petal has a back and its edges catch the light.
sol = petals.modifiers.new("thick", 'SOLIDIFY')
sol.thickness = 0.018
sol.offset = -1

# The heart: a low dome.
bpy.ops.mesh.primitive_uv_sphere_add(segments=32, ring_count=16, radius=0.16, location=(0, 0, 0.13))
heart = bpy.context.active_object
heart.scale = (1, 1, 0.55)
# Stamens: a ring of fine stalks, each with a bead, leaning out.
stamens = []
for k in range(14):
    a = k / 14 * math.tau + (0.11 if k % 2 else 0)
    lean = math.radians(28 + (k % 3) * 6)
    h = 0.22 + (k % 2) * 0.05
    base = Vector((math.cos(a) * 0.12, math.sin(a) * 0.12, 0.15))
    tip = base + Vector((math.cos(a) * math.sin(lean), math.sin(a) * math.sin(lean), math.cos(lean))) * h
    mid = (base + tip) / 2
    bpy.ops.mesh.primitive_cylinder_add(vertices=8, radius=0.008, depth=h, location=mid)
    stalk = bpy.context.active_object
    stalk.rotation_mode = 'QUATERNION'
    stalk.rotation_quaternion = (tip - base).to_track_quat('Z', 'Y')
    bpy.ops.mesh.primitive_uv_sphere_add(segments=12, ring_count=8, radius=0.026, location=tip)
    stamens += [stalk, bpy.context.active_object]

for o in scene.objects:
    o.select_set(True)
bpy.context.view_layer.objects.active = petals
bpy.ops.object.convert(target='MESH')
bpy.ops.object.join()
flower = bpy.context.active_object
flower.name = "flower"
bpy.ops.object.mode_set(mode='EDIT')
bpy.ops.mesh.select_all(action='SELECT')
bpy.ops.mesh.normals_make_consistent(inside=False)
bpy.ops.object.mode_set(mode='OBJECT')
bpy.ops.object.shade_smooth()

tris = sum(len(p.vertices) - 2 for p in flower.data.polygons)
print("FLOWER_TRIS", tris)

# Z stays up: the designer reads coordinates as they are, +Z towards the viewer.
bpy.ops.wm.obj_export(filepath=os.path.join(out_dir, "lotus.obj"), export_selected_objects=True,
                      forward_axis='Y', up_axis='Z', export_materials=False, export_uv=False,
                      export_triangulated_mesh=True)

# ---- Previews: from above as the disc shows it, and from the side to see the depth ----
if not preview:
    print("FLOWER_DONE")
    sys.exit(0)
mat = bpy.data.materials.new("pearl")
mat.use_nodes = True
bsdf = mat.node_tree.nodes["Principled BSDF"]
bsdf.inputs["Base Color"].default_value = (0.86, 0.84, 0.95, 1)
bsdf.inputs["Roughness"].default_value = 0.35
flower.data.materials.append(mat)
world = bpy.data.worlds.new("w")
scene.world = world
world.use_nodes = True
world.node_tree.nodes["Background"].inputs[0].default_value = (0.02, 0.02, 0.03, 1)
world.node_tree.nodes["Background"].inputs[1].default_value = 6.0
light = bpy.data.objects.new("sun", bpy.data.lights.new("sun", 'SUN'))
light.data.energy = 3
light.data.angle = math.radians(25)
light.rotation_euler = (math.radians(50), 0, math.radians(-60))
scene.collection.objects.link(light)
fill = bpy.data.objects.new("fill", bpy.data.lights.new("fill", 'SUN'))
fill.data.energy = 1.2
fill.rotation_euler = (math.radians(-40), 0, math.radians(120))
scene.collection.objects.link(fill)
cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
scene.collection.objects.link(cam)
scene.camera = cam
scene.render.engine = 'BLENDER_EEVEE'
scene.render.resolution_x = scene.render.resolution_y = 640
scene.render.film_transparent = False
for name, loc in [("top", (0, 0, 6)), ("side", (0, -5.2, 2.2))]:
    cam.location = loc
    cam.rotation_euler = (Vector((0, 0, 0.15)) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    cam.data.lens = 60
    scene.render.filepath = os.path.join(out_dir, f"lotus_{name}.png")
    bpy.ops.render.render(write_still=True)
print("FLOWER_DONE")
