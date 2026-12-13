<p align="center">
  <img src="assets/logos/ShredderLogoGlitched.svg" alt="SHREDDER Logo" width="400" />
</p>

# SHREDDER™

**Native, GPU-accelerated 3D CAD, Parametric Sketching & Class-A NURBS Surface Modeling application built in pure Rust.**

> **Package:** `shredder` `v27.1.0` · **Edition:** Rust `2024` · **Engine:** Bevy `0.20` + `wgpu` / WGSL + `bevy_egui` `0.43` · **Kernel:** Pure-Rust Double-Precision (`f64`) Surfacing & Levenberg-Marquardt Constraint Solver (zero external CAD kernels)

---

## Table of Contents

- [Overview](#overview)
- [Workspace Modes](#workspace-modes)
- [Features](#features)
  - [Setup Mode & Asset / CAD I/O](#setup-mode--asset--cad-io)
  - [Class-A NURBS Surface Modeling](#class-a-nurbs-surface-modeling)
  - [Parametric 3D Sketching & Datum Planes](#parametric-3d-sketching--datum-planes)
  - [Levenberg-Marquardt Constraint Solver](#levenberg-marquardt-constraint-solver)
  - [3D Viewport, Shaders, Materials & HDRI](#3d-viewport-shaders-materials--hdri)
  - [Observe Mode, Outliner & Branching History](#observe-mode-outliner--branching-history)
  - [UI Design System & `.shred` Project Format](#ui-design-system--shred-project-format)
- [Controls & Keyboard Shortcuts](#controls--keyboard-shortcuts)
- [Architecture & Project Structure](#architecture--project-structure)
- [Building & Running](#building--running)
- [CI/CD & Releases](#cicd--releases)

---

## Overview

**SHREDDER** combines a modern, borderless frosted-glass pill UI with a pure-Rust double-precision CAD geometry kernel and real-time GPU rendering pipeline:

- **Zero External Geometry Kernels:** All NURBS curve/surface evaluation, variational thin-plate energy minimization, transfinite N-sided patches, Gordon grids, Boehm knot insertion, non-linear constraint solving, SVG parsing, STEP AP203/AP214 parsing/export, and mesh serialization are written directly in Rust.
- **Responsive Low-Power Architecture:** Uses Bevy's reactive event-driven loop (`WinitSettings::reactive_low_power`, `10s` focused / `60s` unfocused idle) with `PresentMode::AutoVsync`, a borderless `1440×900` desktop window, and GPU multi-pass Gaussian backdrop blur behind docked cards and modals.
- **Full Parametric Associativity:** Datum planes, dependent sketches, mirrored objects, and generative NURBS surfaces automatically stay synchronized with upstream edits and record branching snapshots in the scene history tree.

---

## Workspace Modes

SHREDDER organizes modeling workflows into seven workspace stages (`src/view_cube.rs`):

| Mode | Status | Purpose |
| :--- | :--- | :--- |
| **Setup Mode** | Implemented | Reference image import & 2-point calibration, SVG-to-sketch import, textured mesh import (`OBJ`/`GLTF`/`GLB`), exploded STEP import, and multi-format export |
| **Observe Mode** | Implemented | 3D scene inspection, hierarchical outliner search/filtering, per-object material & display overrides, HDRI lighting, and curvature analysis |
| **Sketch Mode** | Implemented | Datum Plane creation, 3D & planar parametric sketching, system-font Sketch Text, SVG wrap-projection, and Levenberg-Marquardt constraint solving |
| **Surface Mode** | Implemented | Class-A `G0–G5` NURBS surfacing (`SuperSurface`, `Stretch`, `Multisection Loft`, `Gordon Grid`, `Blend`, `Extrude`, `Revolve`, `Sweep`), `Freedom NURBS`, `Curve on Surface`, `Split`, `Stitch & Heal` |
| **Organic Mode** | Planned | Freeform / organic sculpting stage (`WORKSPACE_MODE_ENABLED[4] == false`) |
| **Export Mode** | Planned | Dedicated export stage (`WORKSPACE_MODE_ENABLED[5] == false`; full STEP & mesh export is currently available in `File > Export...` / `Ctrl+E` and Setup Mode) |
| **Render Mode** | Planned | Dedicated offline / presentation render stage (`WORKSPACE_MODE_ENABLED[6] == false`) |

---

## Features

### Setup Mode & Asset / CAD I/O

Implemented across [`src/setup_tools.rs`](src/setup_tools.rs) and [`src/cad_io.rs`](src/cad_io.rs):

- **Reference Image Canvases (`PNG` / `JPEG`):**
  - Spawns double-sided textured 3D reference canvases that remain visible across all modes while staying selectable and editable exclusively in Setup Mode.
  - Includes quick plane orientation presets (`XY (Top)`, `XZ (Front)`, `YZ (Side)`), opacity slider (`5%–100%`), aspect ratio lock, direct physical `Width`/`Height` (`mm`), XYZ transform gizmos/scrubbers, and interactive **2-Point Image Calibration** (pick two points on the canvas and enter the real-world distance in `mm`).
- **Vector SVG Import (`SVG`):**
  - Parses SVG paths and primitives directly into editable **Fit-Point Cubic Bezier Sketches** (`BezierHandles`) preserving exact `in_offset` and `out_offset` handles.
- **Textured 3D Mesh Import (`OBJ + MTL`, `GLTF`, `GLB`):**
  - Imports multi-primitive meshes with base color, normal, and metallic-roughness PBR textures, complete with 3D Move/Rotate/Scale gizmos and uniform or per-axis scaling.
- **Exploded STEP Importer (`STEP` / `STP`):**
  - Parses ISO 10303-21 AP203/AP214 files (detecting `mm`, `cm`, `m`, and `inch` units) and explodes individual topological faces into editable `CadSurfaceData` surfaces.
- **Unified Export Modal (`File > Export...` / `Ctrl+E` & Setup Mode):**
  - **STEP (AP214):** Exports exact NURBS B-Spline surfaces in `Millimeters (mm)`, `Centimeters (cm)`, or `Meters (m)` for `Selected` or `Visible` surfaces.
  - **3D Meshes:** Exports selected or visible surfaces and meshes in **Wavefront `.obj` + `.mtl`** (with PNG PBR textures), **Binary `.stl`**, **`.glb`** (single-file glTF 2.0 with embedded PNG PBR textures), or **`.gltf`** (`.gltf` + `.bin` + PNG PBR textures) in `mm`, `cm`, or `m`.

### Class-A NURBS Surface Modeling

Powered by the double-precision (`f64`) kernel in [`src/class_a_kernel.rs`](src/class_a_kernel.rs), [`src/cad_surface.rs`](src/cad_surface.rs), [`src/surface_tools.rs`](src/surface_tools.rs), and [`src/surface_ui.rs`](src/surface_ui.rs):

- **Continuity Control (`G0` – `G5`):**
  - Supports **G0** (Position), **G1** (Tangent), **G2** (Curvature), **G3** (Curvature Rate), **G4** (4th-Order Flow), and **G5** (5th-Order Flow) continuity across boundary joins.
  - Interactive floating viewport `Gn` badges allow clicking to cycle continuity order, flipping tangent bend direction (`+1` / `-1`), reversing edge orientation, and toggling `Align Parent Tangents`.
- **8 Parametric Surface Creation Tools:**
  1. **SuperSurface:** xNURBS-style variational energy-minimized patch for closed loops or `2–24+` boundary edges with optional guide rails (per-rail `0–100%` influence), guide points, `Fairness`, and `Flatness` controls.
  2. **Stretch:** FreeCAD-style `Fill boundary 2–4` supporting `Stretch`, `Coons`, and `Curved` fill algorithms.
  3. **Multisection Loft:** Lofts across `2–32+` open or closed sections with `Smooth Cubic` vs. ruled transitions, `Closed Loft Loop`, guide rails (with per-rail influence), and guide points.
  4. **Gordon Grid:** Surfaces `2+` profiles with rails, 4-sided boundaries, or `M×N` curve networks with guide rails and guide points.
  5. **Blend:** 2-edge `G0–G5` Class-A bridge with `Align`, `Tension`, and `Bulge` parameters.
  6. **Extrude:** Extrudes any sketch or surface edge along `+Z`, `+X`, `+Y`, or `-Z` with `Distance`, `Draft` angle, `Twist`, and `Crown`.
  7. **Revolve:** Revolves a profile curve around `X`, `Y`, or `Z` (`-360°..360°`, `Flip ±` direction, and `Radial Tension`).
  8. **Sweep:** Parallel-transport (Bishop-frame) sweep of a profile along a path curve with `End Scale` and `Twist`.
- **Freeform Sculpting & Surface Modification:**
  - **Freedom NURBS:** Create freeform patches or clone any parametric surface via `Make Editable Copy`. Double-click or click **Edit CVs** to reveal the control cage and 3D XYZ Move Gizmo (`Shift` multi-select), `Boundary Lock`, `Lock Tangent Ring`, boundary extrusion (`E`), `Loop Cut` (`Ctrl+R` Boehm knot insertion), and degree elevation (`Deg U+`, `Deg V+`).
  - **Curve on Surface:** Interactive sliding isoparm preview (`Auto`, `U-Iso`, `V-Iso`; `Tab`/`U`/`V`/Right-click switches direction, `Shift` snaps in `5%` steps) that converts directly into an independent 3D Sketch on release.
  - **Split Surface:** Cuts a target surface with another surface or Datum Plane into trimmed NURBS halves.
  - **Stitch & Heal:** Closes small seam gaps between surface boundaries or SuperSurface trim edges with optional `Smooth G1 Blend`.
  - **Parametric Mirror & Arrays:** Context-menu creation of `Mirrored` surfaces, `Linear Array`, and `Polar Array`.
  - **Surface Diagnostics:** Small-gap detection dialog (*"Points are disconnected, do you want to consider them connected?"*) and a real-time **Curvature Comb Plot** overlay (`U`, `V`, `Boundaries`, configurable scale, density, and sample count).

### Parametric 3D Sketching & Datum Planes

Implemented in [`src/cad_plane.rs`](src/cad_plane.rs), [`src/cad_sketch.rs`](src/cad_sketch.rs), [`src/cad_tools.rs`](src/cad_tools.rs), and [`src/cad_tools_ui.rs`](src/cad_tools_ui.rs):

- **All-in-One Parametric Datum Planes:**
  - 10 FreeCAD-style attachment modes: `Auto (Smart)`, `Origin XY`, `Origin YZ`, `Origin XZ`, `Through Point`, `Normal to Edge`, `Point + Edge`, `Three Points`, `Two Edges`, and `Coplanar / Face`.
  - Eyedropper scene picking (vertices, edges, faces), local XYZ offset, XYZ Euler tilt, `Flip Normal`, bounded size, and `View to Plane` camera alignment.
- **Wrap to Surface (`WrapProjectSession`):**
  - SolidWorks-style wrap projection that maps an entire Datum Plane and all hosted sketches smoothly onto any target CAD surface with configurable inward/outward normal offset (`m`).
- **Planar & Arbitrary 3D Sketches:**
  - Supports `Free 3D`, `XY`, `YZ`, `XZ`, or `Custom Plane` (`Dependent` live-synced or `Independent`).
- **Drawing & Vector Tools (`DrawToolKind` & `SketchSubtool`):**
  - **Points:** Places ungrouped open vertices (`Shift+LMB` during drawing).
  - **Curviline (`Polyline`):** Draw segments convertible per-group to `None`, `Curviline`, `Rational Bezier` (`Deg 1..=12`, per-point weights), `Control Pt NURBS` (`Deg 1..=12`, editable knot vector & draggable knot diamond markers), or `Fit Point Spline` (`Auto`, `Aligned`, and `Alt+Drag` `Free` Bezier handles), plus `Closed` toggle.
  - **Tangent Arc:** `G1` tangent-continuous arc chaining or 3-point arc placement.
  - **Circle / Ellipse:** Unified 5-point double-diameter conic (`[center, a1, a2, b1, b2]`) with `Circle (Equal Ø)` mode.
  - **Polygon:** `3..=64` sides with optional `Regular (Interior Angles)` mode that auto-generates minimal `N - 1` Dropper-linked equal sides and `N - 2` interior angles.
  - **Interactive Fillet & Chamfer:** Live 3D corner preview with numeric radius/distance entry.
  - **Interactive Split Knife:** Multi-pass non-destructive curve splitting with `50%` midpoint snap, exact numeric `%` entry, and construction (`X`) toggling on `SplitPiece` segments.
  - **Sketch Text:** Discovers installed system fonts (via `ttf-parser`), renders live typographic previews (`Size`, `Letter Spacing`, `Line Height`, `U`/`V` offset), converts glyphs to SVG contours, and inserts native Fit-Point Cubic Bezier curves.
- **Sketch Topology & Modifiers:**
  - **Chain (`J` / `Ctrl+G`):** Joins mixed segments in `Chain` mode or unified `Spline` mode.
  - **Blend:** `G^0..G^6` Hermite curve bridge across internal curves, closed curves, split pieces, or cross-sketch external edges, with signed tangent arm length and per-side flip.
  - **Merge (`M`):** Merges two selected vertices while preserving Circle/Ellipse conic structure.
  - **Offset & Thickness:** Planar or view-plane curve offsetting with `Corner: Sharp` (mitered) or `Corner: Arc` (circular fillets) and bidirectional `Thickness`.
  - **Mirror Sketch:** Mirrors across `XY`, `YZ`, `XZ`, or any scene `DatumPlane` in `Dependent` (live-synced) or `Independent` mode.
- **Snapping & Manipulation:**
  - Priority snap engine (`Vertex` including World & Plane Origins, `Mesh Vertex`, `Midpoint`, `Intersect`, `Grid`, `Edge`, `Surface`, `Axes`, `Plane`) with screen-space hysteresis.
  - 3D axis/center gizmos, XYZ/Weight/Knot inspector scrubbers, and Blender-style `G` (Grab), `S` (Scale), `R` (Rotate) modal transforms with `X`/`Y`/`Z` axis lock, `Shift+X/Y/Z` plane lock, and direct numeric keyboard entry.

### Levenberg-Marquardt Constraint Solver

Implemented in [`src/constraint_solver.rs`](src/constraint_solver.rs):

- Custom damped **Levenberg-Marquardt** non-linear solver (`36` max iterations, Cholesky `J^T J` normal equations, finite-difference Jacobian) with live **DOF diagnostics** (`SketchSolverDiagnostics`) and soft-pinning drag solves (`solve_sketch_constraints_lm_drag`).
- **Supported Constraints (`SketchConstraintKind`):**
  - `Fixed` (Position lock in 3D or on active plane)
  - `Distance` (`Direct` 3D, `0.00` coincident snap, Circle/Ellipse `Ø` Diameter or `R` Radius, and local/global `ΔX` / `ΔY` / `ΔZ` channels anchored to vertices, `WorldOrigin`, or `PlaneOrigin`)
  - `Angle` (`0°..360°` wrapping, `Invert` conjugate sweep, 3-point **Theta & Phi** projection workplane angles, and 4-point segment-to-segment angles)
  - `Coincident`, `PointOnObject` (`Edge Fix` sliding along curves/edges/axes/gridlines), `Horizontal`, `Vertical`, `Parallel`, `Perpendicular`, `Tangent`, `Symmetry`, and `Equal`.
- **Dropper Referencing (`ConstraintValueRef`):** Link any scalar distance, axis delta, or angle channel to another constraint (optionally negated for symmetric designs).
- **Interactive Viewport Dimensions:** Drag parallel offset bars and angle arcs directly in 3D, or double-click any dimension label to edit its value inline.

### 3D Viewport, Shaders, Materials & HDRI

Implemented in [`src/viewport.rs`](src/viewport.rs), [`src/view_cube.rs`](src/view_cube.rs), [`src/materials.rs`](src/materials.rs), [`src/hdri.rs`](src/hdri.rs), and `assets/shaders/`:

- **Camera & Navigation:** Default orthographic projection (`MIN_ZOOM_DISTANCE = 1e-4` to `MAX_ZOOM_DISTANCE = 1e6`) with instant Perspective toggle (`Numpad 5`), roll-free Orbit, screen-scaled Pan, Zoom, standard views (`Numpad 1/3/7` + `Ctrl` flip), `Home` framing, 90° CW/CCW roll, and `ViewportInputGate` UI collision blocking.
- **26-Facet Chamfered View Cube:** 6 main octagonal faces, 12 45° edge bevels, and 8 corner facets paired with Display Mode toggles (`Surfaces`, `Wireframe Edges`, `Boundary Edges`, `Vertices`).
- **Infinite Anti-Aliased Grid (`assets/shaders/thin_grid.wgsl`):** Dynamically aligns to the active orthographic plane (`XY`, `XZ`, `YZ`) or ground `XY` in 3D with unified RGB axis colors (`X` Red, `Y` Green, `Z` Blue).
- **Custom Surface Shader & 15 Materials (`assets/shaders/cad_surface.wgsl`):**
  - *Studio & Polymers:* `Default`, `Sculpt Clay`, `Green Plastic`, `Dark Rubber`, `Hologram` (translucent scanline)
  - *Metals & Glass:* `Aluminium Steel`, `Bronze-Gold`, `Rainbow Metal Light`, `Rainbow Metal Dark`, `Rainbow Glass`, `Reflective Poly` (`ReflectivePolycarbonate`)
  - *Class-A Analysis:* `Zebra Stripes`, `Check Normal Matcap`, `Gaussian K` (Gaussian curvature heatmap), `Mean H` (Mean curvature heatmap)
- **HDRI Lighting Engine (`assets/shaders/hdri_backdrop.wgsl`):**
  - Ships with **8 bundled 1K `.exr` HDRIs** (`brown_photostudio_02_1k.exr`, `goegap_1k.exr`, `grasslands_sunset_1k.exr`, `horn-koppe_snow_1k.exr`, `overcast_soil_1k.exr`, `rogland_clear_night_1k.exr`, `satara_night_1k.exr`, `solitude_night_1k.exr`).
  - Supports runtime OpenEXR (`.exr`) and Radiance (`.hdr`) decoding, external HDRI file linking, environment rotation & exposure controls, and `"Only Reflections"` vs. `"Full HDRI Environment"` backdrop display.
- **Starter Primitives (`Add` menu):** `Cube` (default `1.8 × 1.8 × 1.8` startup object), `Chamfered Cylinder`, `Class-A Curved Patch`, `Torus Knot`, and `Studio Sphere`.

### Observe Mode, Outliner & Branching History

Implemented in [`src/app_ui.rs`](src/app_ui.rs) and [`src/scene_objects.rs`](src/scene_objects.rs):

- **Scene Objects Outliner:** Multi-token search across object name, kind, 24h creation timestamp, date, effective material, and state flags (`visible`/`hidden`, `selectable`/`locked`); Explorer-style `Shift`-range & `Ctrl`-toggle multi-selection; inline rename; and context menu (`Edit`, `Frame Object`, `Duplicate`, `Rename`, per-object `Material` / display / edge / vertex overrides, `Mirror`, `Linear/Polar Array`, `Make Editable`, `Isolate`, `Show All`, `Delete`).
- **Zen Focus Mode (`H`):** Toggles all floating UI panels off for distraction-free modeling.
- **History Tree Mind-Map (`Ctrl+H`):** Interactive branching snapshot graph with tidy-tree layout, search, pan/zoom canvas, manual `+ Checkpoint`, memory telemetry (`RAM`), and `Purge Heavy` pruning of non-current snapshots `>= 8 KB`.

### UI Design System & `.shred` Project Format

Specified in [`UI_DESIGN_SPEC.txt`](UI_DESIGN_SPEC.txt) and implemented in [`src/ui/`](src/ui/), [`src/backdrop_blur.rs`](src/backdrop_blur.rs), and [`src/project_file.rs`](src/project_file.rs):

- **Frosted Pill UI Kit:** `Poppins-Bold.ttf` + `egui-phosphor` Fill icons, `100%` pill corner radius (`height * 0.5`), borderless gradient cards (`22 px` radius), `2 px` linear dividers & active input strokes, `160 ms` transitions, Blender-style edge-wrapping `ShredderNumberField` scrubbers, and multi-pass GPU Gaussian backdrop blur (`assets/shaders/backdrop_blur.wgsl`).
- **4 Theme Modes:** Standard Dark (`#000000` canvas), Low-Glare Studio Light (`#B2B8C0` slate mist), Dark Accented, and Light Accented with a live HSL-derived Global Color Picker and persisted theme settings.
- **`.shred` Project Archives:** Deflate-compressed ZIP container (`shredder-project` `v1` with CRC32) bundling `project.json` (preferences, theme, HDRI state, workspace mode, camera/display state, sketches, datum planes, parametric surfaces, history tree, solid visibility) alongside `meshes/` and `images/` asset directories.

---

## Controls & Keyboard Shortcuts

### File, Edit & Global UI

| Action | Shortcut |
| :--- | :--- |
| New / Open / Save / Save As | `Ctrl+N` · `Ctrl+O` · `Ctrl+S` · `Ctrl+Shift+S` |
| Export (STEP / OBJ / STL / GLB / GLTF) | `Ctrl+E` |
| Undo / Redo | `Ctrl+Z` · `Ctrl+Y` |
| Cut / Copy / Paste / Select All / Delete | `Ctrl+X` · `Ctrl+C` · `Ctrl+V` · `Ctrl+A` · `Del` |
| Zen Focus Mode | `H` |
| History Tree Mind-Map | `Ctrl+H` |
| Controls & Shortcuts Help | `?` |

### 3D Viewport Navigation & Transforms

| Action | Shortcut |
| :--- | :--- |
| Orbit Camera | `Middle Mouse` or `Alt + Left Drag` |
| Pan View | `Shift + Middle Drag` |
| Zoom | `Mouse Wheel` or `Ctrl + Middle Drag` |
| Front / Right / Top View (`+Ctrl` Opposite) | `Numpad 1` · `Numpad 3` · `Numpad 7` |
| Orthographic / Perspective Toggle | `Numpad 5` |
| Frame Scene / Reset Camera Pivot | `Home` |
| Box Select | `Left Drag` in Select Mode (`+Shift` toggle) |
| Grab / Scale / Rotate Modal | `G` · `S` · `R` (with `X`/`Y`/`Z` axis or `Shift+X/Y/Z` plane lock) |

### Sketch & Surface Workflows

| Action | Shortcut |
| :--- | :--- |
| Toggle Draw / Select (Sketch Mode) | `Tab` |
| Open Point / End Draw | `Shift + LMB` · `Enter` or `Esc` |
| Group / Chain (`+Shift` Ungroup) | `J` or `Ctrl+G` |
| Merge Selected Vertices (2 pts) | `M` |
| Free Bezier Handle | `Alt + Drag Handle` |
| Extrude Freedom NURBS Boundary | `E` |
| Loop Cut (Freedom NURBS) | `Ctrl+R` |
| Flip Curve-on-Surface Direction / 5% Snap | `Tab` / `U` / `V` / `Right-Click` · `Shift` |

---

## Architecture & Project Structure

```text
shredder/
├── .github/workflows/release.yml   # Multi-OS CI build & GitHub Release packaging
├── Cargo.toml                      # Crate manifest & dependencies (shredder v27.1.0)
├── UI_DESIGN_SPEC.txt              # Pixel metrics, color palettes & component design rules
├── assets/
│   ├── fonts/Poppins-Bold.ttf      # Primary UI typeface
│   ├── hdris/                      # 8 bundled 1K .exr HDRI environments
│   ├── logos/                      # Vector brand mark & wordmark SVGs
│   └── shaders/
│       ├── backdrop_blur.wgsl      # Multi-pass Gaussian UI backdrop blur
│       ├── cad_surface.wgsl        # PBR + iridescence/hologram + Zebra/K/H analysis shader
│       ├── hdri_backdrop.wgsl      # Equirectangular HDRI skybox shader
│       └── thin_grid.wgsl          # Anti-aliased infinite axis/grid shader
└── src/
    ├── main.rs                     # App boot, Bevy plugins, window config, reactive Winit loop
    ├── lib.rs                      # Library module exports
    ├── app_ui.rs                   # Top menus, .shred dialogs, Outliner, Context Menu, History Tree
    ├── backdrop_blur.rs            # GPU render graph node for frosted UI backdrop blur
    ├── cad_io.rs                   # PNG/JPEG, SVG, TTF text, OBJ/GLTF/GLB, STEP I/O & Plane Wrap
    ├── cad_plane.rs                # Parametric DatumPlaneData & 10 FreeCAD-style attachment modes
    ├── cad_sketch.rs               # 3D/planar Sketch model, NURBS/Bezier/Conic/Polygon, Split/Blend/Offset
    ├── cad_surface.rs              # SurfaceRecipe, ContinuityOrder (G0–G5), STEP exporter, surface ops
    ├── cad_tools.rs                # Draft session, modal G/S/R transforms, snap engine, SceneHistory
    ├── cad_tools_ui.rs             # Sketch, Datum Plane, Text, Wrap, Constraint & Dimension UI
    ├── class_a_kernel.rs           # Pure-Rust f64 NURBS, Bezier, NSidedPatch, Gordon, Loft & RBF kernel
    ├── constraint_solver.rs        # Damped Levenberg-Marquardt non-linear CAD constraint solver
    ├── hdri.rs                     # EXR/HDR decoder, cubemap/reflection synthesis & backdrop state
    ├── materials.rs                # 15 CadMaterialKind shaders & live sphere preview renderer
    ├── project_file.rs             # .shred ZIP archive reader/writer & JSON manifest schema
    ├── scene_objects.rs            # CadSceneObject metadata, search query matcher & overrides
    ├── setup_tools.rs              # Setup Mode workbench, image calibration & mesh/SVG/STEP import
    ├── surface_tools.rs            # Surface Mode ECS systems, Freedom CV edit, Curve-on-Surface, Split/Stitch
    ├── surface_ui.rs               # Surface inspector, continuity pills, Curvature Comb & Export modal
    ├── svg.rs                      # SVG parser & tiny-skia straight-alpha rasterizer
    ├── view_cube.rs                # 26-facet chamfered View Cube, workspace modes & viewport toolbar
    ├── viewport.rs                 # Camera orbit/pan/zoom, grid, picking, gizmos & system schedule
    └── ui/                         # Custom Shredder UI toolkit (theme, buttons, cards, sliders, etc.)
```

---

## Building & Running

### Prerequisites

- **Rust Toolchain:** Stable Rust supporting `edition = "2024"` ([rustup.rs](https://rustup.rs/))
- **Windows (`x86_64-pc-windows-msvc`):** Visual Studio Build Tools with MSVC C++ workload (`link.exe` available on `PATH`, e.g., via VS Developer Command Prompt / `vcvars64.bat`)
- **Linux (`x86_64-unknown-linux-gnu`):** System development libraries required by Bevy / `winit` / `rfd`:

```bash
sudo apt-get update
sudo apt-get install -y g++ pkg-config libx11-dev libasound2-dev libudev-dev libxkbcommon-x11-dev libwayland-dev libxkbcommon-dev
```

### Build, Run & Test

```bash
# Run in development mode (dependencies build with opt-level = 3)
cargo run

# Build optimized release binary
cargo build --release

# Run the unit test suite
cargo test
```

> **Note:** When running a packaged binary directly, keep the `assets/` directory alongside the executable so bundled fonts, shaders, logos, and `.exr` HDRIs are available at runtime.

---

## CI/CD & Releases

Automated builds and GitHub Releases are configured in [`.github/workflows/release.yml`](.github/workflows/release.yml):

- **Platforms:** `windows-latest` (`x86_64-pc-windows-msvc` `.zip`) and `ubuntu-latest` (`x86_64-unknown-linux-gnu` `.tar.gz`), each packaged with the release binary and `assets/`.
- **Triggers:** Pushes/PRs to `main`, version tags (`v*`), and manual `workflow_dispatch`.
