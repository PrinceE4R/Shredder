<p align="center">
  <img src="assets/logos/ShredderLogoGlitched.svg" alt="SHREDDER Logo" width="400" />
</p>

<h1 align="center">SHREDDER™</h1>

<p align="center">
  <strong>Native, GPU-accelerated 3D CAD, Parametric Sketching &amp; Class-A NURBS Surface Modeler built in pure Rust.</strong><br/>
  Licensed under the <a href="LICENSE">Mozilla Public License 2.0 (MPL-2.0)</a>.
</p>

SHREDDER is a fast, zero-external-kernel 3D CAD application that combines a frosted-glass pill UI with a double-precision (`f64`) NURBS surfacing kernel, a non-linear parametric sketch solver, and real-time PBR + curvature analysis rendering.

---

## Main Features

- **Pure-Rust Class-A NURBS Kernel (`f64`):** `G0–G5` continuity surfacing (`SuperSurface`, `Fill Surface`, `Stretch`, `Multisection Loft`, `Gordon Grid`, `Blend`, `Extrude`, `Revolve`, `Sweep`), `Freedom NURBS` CV sculpting, `Curve on Surface`, `Curve on Datum`, `Split Surface`, `Stitch & Heal`, and real-time Curvature Combs.
- **Parametric 3D & Planar Sketching:** Datum Planes (10 attachment modes), Polylines, Rational Beziers, Control-Point NURBS, Fit-Point Splines, Tangent Arcs, Circles/Ellipses, Polygons, Sketch Text (system fonts), Wrap-to-Surface, Fillet/Chamfer, Split Knife, Blend, Offset, and a damped Levenberg-Marquardt constraint solver.
- **Setup, Drag-and-Drop & Multi-Format CAD I/O:** Import reference images (`PNG`/`JPEG`) with 2-point real-world calibration, vector `SVG` sketches, textured `OBJ`/`GLTF`/`GLB`/`STL` meshes, and exploded `STEP` (`AP203`/`AP214`) surfaces — or drag-and-drop files and web images directly into the viewport. Export exact NURBS `STEP (AP214)` or `.obj`, `.stl`, `.glb`, `.gltf` meshes.
- **Real-Time Studio Viewport:** 15 materials (studio, metals, hologram, Zebra Stripes, Gaussian `K` & Mean `H` curvature heatmaps), 8 bundled 1K `.exr` HDRIs, 26-facet View Cube, Zen Mode (Hide UI / Hide Grid & Axes), Branching History Mind-Map (`Ctrl+H`), and `.shred` project archives.

---

## Workspace Modes & Basic Usage

| Mode | What It's For | Basic Usage |
| :--- | :--- | :--- |
| **Setup Mode** | Reference canvases, mesh/SVG/STEP import & export | Import images, SVGs, `OBJ`/`GLTF`/`GLB`/`STL` meshes, or `STEP` files (or drag & drop into the viewport). Click to select; **Right-click → Edit in Setup Mode** to Move/Rotate/Scale (`G`/`R`/`S`) or run 2-point image calibration. |
| **Observe Mode** | Scene inspection, materials, HDRIs & history | Orbit (`Middle Mouse` / `Alt+Left Drag`), Pan (`Shift+Middle`), Zoom (`Wheel`). Search the Scene Objects outliner, override per-object materials/display, switch HDRI lighting, or open History Tree (`Ctrl+H`). |
| **Sketch Mode** | Datum Planes & parametric 2D/3D sketching | Create a Datum Plane or Sketch from the right panel. Press `Tab` to toggle Draw/Select, draw curves or `Sketch Text`, apply `Ruler` constraints & dimensions, and double-click dimensions to edit values inline. |
| **Surface Mode** | Class-A `G0–G5` NURBS surfacing & CV sculpting | Pick sketch/surface edges to build `SuperSurface`, `Fill`, `Stretch`, `Loft`, `Gordon Grid`, `Blend`, `Extrude`, `Revolve`, or `Sweep`. Click floating `Gn` badges to tune continuity; **Right-click → Edit in Surface Mode** for CV sculpting, `Loop Cut` (`Ctrl+R`), or `Extrude` (`E`). |
| **Organic / Export / Render** | Planned upcoming stages | Dedicated stages coming later (`File > Export...` / `Ctrl+E` is already available in all modes). |

---

## Screenshots

<p align="center">
  <img src="assets/screenshots/Winter_Butterfly.png" alt="SHREDDER Winter Butterfly Surface" width="48%" />
  <img src="assets/screenshots/Curve_Surf.png" alt="SHREDDER Curve and Surface Modeling" width="48%" />
</p>
<p align="center">
  <img src="assets/screenshots/GaussK_MeanH.png" alt="SHREDDER Gaussian K & Mean H Curvature Analysis" width="48%" />
  <img src="assets/screenshots/Revolution_Cap.png" alt="SHREDDER Revolution & Cap Surfacing" width="48%" />
</p>
<p align="center">
  <img src="assets/screenshots/Waterfall_Split.png" alt="SHREDDER Waterfall Split Surface" width="48%" />
</p>

---

<p align="center">
  <a href="https://shredder-software.github.io/Shredder/index.html#download">
    <img src="assets/logos/ShredderDownload.png" alt="Download SHREDDER" width="320" />
  </a>
</p>

---

## Build & Install Guide

### Windows

```text
Download from website or from releases, or ask your ai agent to build it
```

### Linux

- **Flatpak (Universal — Ubuntu, Arch, Fedora, Debian, Mint, SteamOS, openSUSE, NixOS):**
  Install the release `.flatpak` bundle:
  ```bash
  flatpak install --user shredder-v27.1-x86_64.flatpak
  ```
  Or build locally from [`packaging/flatpak/io.github.shredder_software.Shredder.yml`](packaging/flatpak/io.github.shredder_software.Shredder.yml) after vendoring crates (`mkdir -p .cargo && cargo vendor --locked vendor > .cargo/config.toml`).
- **Ubuntu / Debian (`.deb`):**
  ```bash
  sudo apt install ./shredder_27.1.0_amd64.deb
  ```
- **Arch Linux (`.pkg.tar.zst` / `PKGBUILD`):**
  Install the release package:
  ```bash
  sudo pacman -U shredder-27.1.0-1-x86_64.pkg.tar.zst
  ```
  Or build from [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD):
  ```bash
  cd packaging/arch && makepkg -si
  ```
- **Any Linux Distro (Portable `.tar.gz`):**
  Extract and run `./shredder`, or run `./install.sh` to install the binary, `assets/`, desktop launcher, icon, and `.shred` file association (`~/.local` or `sudo ./install.sh` for `/usr/local`).
- **Building from source on Linux:**
  ```bash
  # Ubuntu / Debian
  sudo apt-get update
  sudo apt-get install -y g++ pkg-config libx11-dev libasound2-dev libudev-dev libxkbcommon-x11-dev libwayland-dev libxkbcommon-dev libdbus-1-dev

  # Arch Linux
  sudo pacman -S --needed base-devel rust pkgconf alsa-lib dbus libx11 libxkbcommon libxkbcommon-x11 systemd-libs vulkan-icd-loader wayland xdg-desktop-portal

  # Fedora
  sudo dnf install -y gcc-c++ pkgconf-pkg-config libX11-devel alsa-lib-devel systemd-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel dbus-devel

  cargo build --release
  ```

### Mac

Why do you even have a mac? just build it yourself using ai

### Android

Why would you want to run a CAD app on a phone? You know what I will make it happen someday. Nothing for now

### iOS

Why are we talking about this again? Oh, IPad User? Same as Android.. Someday

### Web

Yeah.. Right.. That thing exists too.. IDK

---

## Additional Information (For Mentally Unstable or AI Agents)

> **Package:** `shredder` `v27.1.0` · **Edition:** Rust `2024` · **Engine:** Bevy `0.20` + `wgpu` / WGSL + `bevy_egui` `0.43` · **Kernel:** Pure-Rust Double-Precision (`f64`) Surfacing & Levenberg-Marquardt Constraint Solver (zero external CAD kernels)

### Core Architecture Overview

- **Zero External Geometry Kernels:** All NURBS curve/surface evaluation, variational thin-plate energy minimization, FreeCAD-style `Surface::Filling` (`BRepFill_Filling` / `GeomPlate_BuildPlateSurface`), transfinite N-sided patches, Gordon grids, Boehm knot insertion, non-linear constraint solving, SVG parsing, STEP AP203/AP214 parsing/export, and mesh serialization (`OBJ`/`GLTF`/`GLB`/`STL`) are written directly in Rust.
- **Responsive Low-Power Loop:** Uses Bevy's reactive event-driven loop (`WinitSettings::reactive_low_power`, `10s` focused / `60s` unfocused idle) with `PresentMode::AutoVsync`, a borderless `1440×900` desktop window, and GPU multi-pass Gaussian backdrop blur behind docked cards and modals.
- **Full Parametric Associativity:** Datum planes, dependent sketches, mirrored objects, and generative NURBS surfaces automatically stay synchronized with upstream edits and record branching snapshots in `SceneHistory`.

### Detailed Module & Feature Reference

- **Setup Mode & Asset / CAD I/O ([`src/setup_tools.rs`](src/setup_tools.rs), [`src/cad_io.rs`](src/cad_io.rs), [`src/win_drop.rs`](src/win_drop.rs)):**
  - **Reference Image Canvases (`PNG` / `JPEG` / `WEBP` / `BMP` / `GIF`):** Double-sided textured 3D canvases visible in all modes and editable in Setup Mode; plane orientation presets (`XY`, `XZ`, `YZ`), opacity (`5%–100%`), aspect lock, physical `Width`/`Height` (`mm`), XYZ gizmos/scrubbers, and **2-Point Image Calibration**.
  - **Vector SVG Import (`SVG`):** Converts SVG paths and primitives into Fit-Point Cubic Bezier Sketches (`BezierHandles`) with exact `in_offset`/`out_offset` handles.
  - **Textured & Polygon Mesh Import (`OBJ + MTL`, `GLTF`, `GLB`, `STL`):** Imports multi-primitive meshes with PBR textures (base color, normal, metallic-roughness) and binary/ASCII `.stl` files, with 3D Move/Rotate/Scale gizmos and uniform/per-axis scaling.
  - **External Drag-and-Drop:** Uses Bevy's `FileDragAndDrop` across platforms plus a native Windows OLE `IDropTarget` implementation (`src/win_drop.rs`) supporting File Explorer (`CF_HDROP`), virtual browser archives (`FileGroupDescriptorW` + `FileContents`), clipboard/image MIME streams, HTML `<img>` / search-engine redirect URL unwrapping + WinINet/urlmon download, `text/uri-list`, and `CF_DIBV5`/`CF_DIB`.
  - **Exploded STEP Importer (`STEP` / `STP`):** Parses ISO 10303-21 AP203/AP214 (`mm`, `cm`, `m`, `inch`) and explodes topological faces into editable `CadSurfaceData` surfaces.
  - **Unified Export Modal (`Ctrl+E`):** Exports exact NURBS B-Spline **STEP (AP214)** and **`.obj` + `.mtl`**, **Binary `.stl`**, **`.glb`**, or **`.gltf`** (`mm`, `cm`, `m`) for `Selected` or `Visible` objects.
- **Class-A NURBS Kernel & Surface Mode ([`src/class_a_kernel.rs`](src/class_a_kernel.rs), [`src/cad_surface.rs`](src/cad_surface.rs), [`src/surface_tools.rs`](src/surface_tools.rs), [`src/surface_ui.rs`](src/surface_ui.rs)):**
  - **Continuity (`G0–G5`):** Floating viewport `Gn` badges cycle continuity order, flip tangent bend (`+1` / `-1`), reverse edge orientation, and toggle `Align Parent Tangents`.
  - **9 Surface Creation Tools:** `SuperSurface` (variational N-sided/closed-loop patch with guide rails, guide points, `Fairness`, `Flatness`), `Fill Surface` (`Surface::Filling` thin-plate solver with `Degree`, `Pts / Curve`, `Iterations`, `Anisotropy`, guide rails & points), `Stretch` (`Stretch`, `Coons`, `Curved`), `Multisection Loft` (`2–32+` sections, `Smooth Cubic` vs ruled, `Closed Loft Loop`, guide rails & points), `Gordon Grid` (`2+` profiles with rails, 4-sided boundaries, `M×N` networks), `Blend` (`G0–G5` bridge with `Align`, `Tension`, `Bulge`), `Extrude` (`Distance`, `Draft`, `Twist`, `Crown`), `Revolve` (`-360°..360°`, `Flip ±`, `Radial Tension`), and `Sweep` (Bishop-frame parallel transport with `End Scale`, `Twist`).
  - **Surface Modification & Diagnostics:** `Freedom NURBS` (`Make Editable Copy`, CV Move Gizmo with `Shift` multi-select, `Boundary Lock`, `Lock Tangent Ring`, boundary extrusion `E`, Boehm `Loop Cut` `Ctrl+R`, degree elevation `Deg U+`/`Deg V+`), `Curve on Surface` (sliding isoparm preview with `Tab`/`U`/`V`/Right-click switch and `Shift` `5%` snap), `Curve on Datum` (exact surface–Datum Plane intersection curves converted to a hosted Datum Plane Sketch), `Split Surface`, `Stitch & Heal` (`Smooth G1 Blend`), `Mirror`, `Linear/Polar Array`, gap-healing prompt, and real-time **Curvature Comb Plot**.
- **Parametric Sketching, Datum Planes & Solver ([`src/cad_plane.rs`](src/cad_plane.rs), [`src/cad_sketch.rs`](src/cad_sketch.rs), [`src/cad_tools.rs`](src/cad_tools.rs), [`src/cad_tools_ui.rs`](src/cad_tools_ui.rs), [`src/constraint_solver.rs`](src/constraint_solver.rs)):**
  - **Datum Planes:** 10 attachment modes (`Auto (Smart)`, `Origin XY/YZ/XZ`, `Through Point`, `Normal to Edge`, `Point + Edge`, `Three Points`, `Two Edges`, `Coplanar / Face`), eyedropper picking, local XYZ offset, Euler tilt, `Flip Normal`, `View to Plane`, and `Wrap to Surface` (`WrapProjectSession`).
  - **Sketch Primitives & Modifiers:** `Points`, `Curviline` (`None`, `Curviline`, `Rational Bezier` Deg `1..=12`, `Control Pt NURBS` Deg `1..=12`, `Fit Point Spline`, `Closed`), `Tangent Arc`, `Circle / Ellipse` (5-point double-diameter conic), `Polygon` (`3..=64` sides, `Regular`), `Fillet & Chamfer`, `Split Knife`, `Sketch Text` (`ttf-parser` system font discovery + `/run/host/fonts` for Flatpak), `Chain` (`J`/`Ctrl+G`), `Blend` (`G^0..G^6`), `Merge` (`M`), `Offset & Thickness` (`Sharp`/`Arc`), and `Mirror Sketch`.
  - **Levenberg-Marquardt Solver:** Damped LM solver (`36` max iterations, Cholesky `J^T J`, finite-difference Jacobian), live DOF diagnostics (`SketchSolverDiagnostics`), soft-pinning drag (`solve_sketch_constraints_lm_drag`), `Fixed`, `Distance` (`Direct`, `Ø`/`R`, local/global `ΔX`/`ΔY`/`ΔZ`), `Angle` (`0°..360°`, `Invert`, 3-pt Theta/Phi, 4-pt), `Coincident`, `PointOnObject`, `Horizontal`, `Vertical`, `Parallel`, `Perpendicular`, `Tangent`, `Symmetry`, `Equal`, and Dropper referencing (`ConstraintValueRef`).
- **Viewport, Shaders, UI & `.shred` Format ([`src/viewport.rs`](src/viewport.rs), [`src/view_cube.rs`](src/view_cube.rs), [`src/materials.rs`](src/materials.rs), [`src/hdri.rs`](src/hdri.rs), [`src/ui/`](src/ui/), [`src/backdrop_blur.rs`](src/backdrop_blur.rs), [`src/project_file.rs`](src/project_file.rs)):**
  - Orthographic (`1e-4` to `1e6`) / Perspective camera, 26-facet View Cube, `Zen Mode` dropdown (`Hide UI` `H` and `Hide Grid & Axes`), 4 Theme Modes (`theme.cfg`), `hdri.cfg`, multi-pass Gaussian backdrop blur (`assets/shaders/backdrop_blur.wgsl`), `.shred` ZIP archive (`project.json` + `meshes/` + `images/`), and per-user Windows `.shred` OpenWith self-registration (`HKCU\Software\Classes`) + WiX MSI installer ([`installer/shredder.wxs`](installer/shredder.wxs)).

### Keyboard Shortcuts

| Context | Action | Shortcut |
| :--- | :--- | :--- |
| Global | New / Open / Save / Save As / Export | `Ctrl+N` · `Ctrl+O` · `Ctrl+S` · `Ctrl+Shift+S` · `Ctrl+E` |
| Global | Undo / Redo / Cut / Copy / Paste / Select All / Delete | `Ctrl+Z` · `Ctrl+Y` · `Ctrl+X` · `Ctrl+C` · `Ctrl+V` · `Ctrl+A` · `Del` |
| Global | Zen Focus Mode / History Mind-Map / Help | `H` · `Ctrl+H` · `?` |
| Viewport | Orbit / Pan / Zoom / Frame Origin | `Middle` or `Alt+LMB` · `Shift+Middle` · `Wheel` or `Ctrl+Middle` · `Home` |
| Viewport | Box Select / Modal Grab, Scale, Rotate | `LMB Drag` (`+Shift`) · `G` / `S` / `R` (`X`/`Y`/`Z`, `Shift+X/Y/Z`) |
| Sketch | Draw↔Select / Open Point / End Draw / Chain / Merge / Free Handle | `Tab` · `Shift+LMB` · `Enter`/`Esc` · `J`/`Ctrl+G` · `M` · `Alt+Drag` |
| Surface | Extrude Boundary / Loop Cut / Curve-on-Surface Flip & 5% Snap | `E` · `Ctrl+R` · `Tab`/`U`/`V`/`RMB` · `Shift` |

### Project Structure

```text
shredder/
├── .github/workflows/release.yml   # Windows, Ubuntu (.tar.gz + .deb), Flatpak & Arch CI/Release
├── Cargo.toml                      # Crate manifest (rfd uses xdg-portal + wayland on Linux/BSD)
├── installer/                      # Windows WiX v4 MSI installer & icon
├── packaging/
│   ├── arch/PKGBUILD               # Arch Linux package recipe
│   ├── flatpak/                    # Freedesktop 25.08 Flatpak manifest
│   └── linux/                      # .desktop, .metainfo.xml, .shred MIME XML, 256px icon, install.sh
├── assets/                         # Poppins-Bold.ttf, 8x 1K .exr HDRIs, SVGs/PNGs, 4x WGSL shaders
└── src/                            # Pure-Rust CAD kernel, solver, I/O, Bevy renderer & egui UI
```

### Build, Test & CI Details

- **Windows (`x86_64-pc-windows-msvc`):** Requires Visual Studio Build Tools with MSVC C++ workload (`vcvars64.bat` on `PATH` for `link.exe` and Windows SDK `rc.exe` used by [`build.rs`](build.rs)).
- **Linux (`x86_64-unknown-linux-gnu`):** `rfd v0.17.2` uses `features = ["xdg-portal", "wayland"]` on Unix desktops (no `libgtk-3-dev` required). `locate_hdris_directory()` resolves `SHREDDER_ASSETS_DIR`, `<exe_prefix>/share/shredder/assets/hdris`, `XDG_DATA_DIRS`, `/app/share/shredder/assets/hdris`, `/usr/local/share/shredder/assets/hdris`, and `/usr/share/shredder/assets/hdris`.
- **Commands:** `cargo run`, `cargo build --release --locked`, `cargo test --release --locked`.
- **CI/CD ([`.github/workflows/release.yml`](.github/workflows/release.yml)):** Builds and runs tests on `windows-latest` (`.zip`) and `ubuntu-latest` (`.tar.gz` + `.deb`), builds universal `.flatpak` via `flatpak/flatpak-github-actions/flatpak-builder@v6` (`freedesktop-25.08`), and builds `.pkg.tar.zst` inside `archlinux:latest` via `makepkg`.
