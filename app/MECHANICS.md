# DesignDoll 6.1.0.1 — Decompiled Mechanics, Formulas & Function Addresses

All constants, equations, clamping limits, bone mass weights, and camera formulas below were extracted by decompiling the IL bytecode and PE metadata (`ImageBase = 0x00400000`) of `D:\Program Files (x86)\DesignDoll\data\6.1.0.1\DesignDoll.exe` alongside `Content\model\*.xnb`, `Data\effect\*.nef`, and `Data\layout\setting.lst`.

---

## 1. Camera System & Projection Formulas

### 1.1 Startup Framing Distance — `DesignDoll.Camera.AppStartCameraLenApply` (`0x0043590c`, token `0x06000300`)
- Bounding model radius constant: `R = 40.0` units.
- Perspective mode:
  $$\text{len} = \frac{40.0}{\sin(\text{radians}(\text{fov} / 2.0))}$$
  At default `WorkingCameraFOV = 26.0°`: `len = 40.0 / sin(13°) = 177.816` units.
- Orthographic mode:
  $$\text{len} = \begin{cases} \frac{2.0 \cdot 40.0}{\text{aspect}} & \text{if } \text{aspect} < 1.0 \\ 2.0 \cdot 40.0 = 80.0 & \text{if } \text{aspect} \ge 1.0 \end{cases}$$

### 1.2 General Framing Helper — `DesignDoll.Camera.Radius2WorkingCameraLen` (`0x00435844`, token `0x060002ff`)
- Perspective mode (`aspect < 1.0` uses `fov * aspect`, otherwise `fov`):
  $$\text{len} = \frac{\text{Radius}}{\sin(\text{radians}(\text{eff\_fov} / 2.0))}$$
- Orthographic mode: `2.0 * Radius / aspect` (when `aspect < 1.0`) or `2.0 * Radius`.

### 1.3 View & Projection Matrices — `DesignDoll.Camera.DrawReady` (`0x00433c74`, token `0x060002f7`) & `DesignDoll.CustomCamera.DrawReady` (`0x00415400`, token `0x06000138`)
- Camera position from spherical angles (`_angleW`, `_angleH`, `_len`, `_eye`):
  1. `eyeVec = RotY(ToRadians(angleW)) * (0, 0, +1)` (`Vector3.Backward`)
  2. `cross = Cross(eyeVec, (0, 1, 0))`
  3. `eyeVec = RotAxis(cross, ToRadians(angleH)) * eyeVec`
  4. `cameraPos = eye + eyeVec * len`
  5. `up = RotAxis(eyeVec, ToRadians(roll)) * (0, 1, 0)`
  6. `view = CreateLookAt(cameraPos, eye, up)`
- Perspective projection: `CreatePerspectiveFieldOfView(ToRadians(fov), aspect, View_near=5.0, View_far=15000.0)`.
- Orthographic projection (`0x00433c74` IL_0253 & `0x00415400` IL_0218):
  `CreateOrthographic(width = len * aspect, height = len, near = 0.001, far = View_far)`.
- Lens Perspective (`0x00415400` IL_02d1): uses `_LensPers_Range` (default `80.0°` from `CameraTagData..ctor` `0x0043a878`) as FOV.
- Default `CameraTagData..ctor` (`0x0043a878`, token `0x06000432`):
  - `_len = 135.7071`, `_angleW = 30.0°`, `_angleH = 10.0°`, `_eye = (0, 41.19678, 0)`, `_fov = 26.0°`, `_roll = 0.0°`, `_perspectiveType = Real (3)`.
  - `_FakePers_Start = 0.4846681`, `_FakePers_End = 29.08009`, `_FakePers_StartFOV = 40.0°`, `_FakePers_EndFOV = 80.0°`.
  - `_RealPers_Far = 1000.0`, `_RealPers_Range = 40.0`, `_LensPers_Range = 80.0`.
  - `_Guides_Mode = 0`, `_Guides_Color = 125`, `_Guides_Opacity = 0.5`.

### 1.4 Orbit, Pan & Zoom Controls — `DesignDoll.Camera..cctor` (`0x00433c10`), `MoveUpdate` (`0x00433f90`), `Rot` (`0x00434d78`), `Zoom` (`0x00434e20`), `Move` (`0x00434cf8`)
- Sensitivity defaults (`0x00433c10`, token `0x060002f6`): `MouseRotW = 0.1`, `MouseRotH = 0.1`, `MouseScale = 0.1`, `MouseTrans = 0.1`.
- Orbit (`0x00433f90` IL_00f3..IL_014a):
  - `angleW = temp_angleW - 360.0 * (dx / windowWidth) * 13.0 * MouseRotW`
  - `angleH = temp_angleH + 180.0 * (dy / windowHeight) * 13.0 * MouseRotH`
- Angle clamping & wrapping (`Camera.Rot` `0x00434d78`):
  - `angleW` wrapped into `[-180.0°, +180.0°]`, `angleH` clamped to `[-89.0°, +89.0°]`, rounded to 1 decimal (`Math.Round(v, 1)`).
- Mouse wheel zoom (`MoveUpdate` `0x00433f90` IL_0022..002e & `Camera.Zoom` `0x00434e20`):
  - Wheel delta scaled by `-0.5`.
  - For Normal/Real perspective: `fov_scale = max(0.5, 1.0 / tan(ToRadians(fov)))`.
  - `new_len = max(0.005, beforeLen + add * fov_scale * MouseScale)`.
- Pan (`MoveUpdate` `0x00433f90` IL_0154..0198):
  - `eye = temp_eye + cross1 * dx * MouseTrans + cross2 * dy * MouseTrans`.

---

## 2. Anatomical Center of Gravity — `DesignDoll.CenterOfGravity`

Decompiled from `Update` (`0x0040b790`, token `0x0600009a`), `GravityHelper` (`0x0040bf80`, token `0x0600009b`), and `CenterHelper` (`0x0040bfcc`, token `0x0600009c`):

- Each body segment's mass is scaled by its bone volume `scale.x * scale.y * scale.z`, and its center lies at fraction `boneRange` along the bone segment plus local `YaxisOffset`:
  - **Head** (`bone 7 -> 8`): base mass `10.0`, `boneRange = 0.45`, `YaxisOffset = -1.0`.
  - **Torso** (`bones 1, 2, 3, 4` average volume): base mass `50.0`.
  - **Left & Right Upper Arm** (`bones 10 -> 11`, `15 -> 16`): base mass `5.0` each, `boneRange = 0.45`, `YaxisOffset = 0.0`.
  - **Left & Right Forearm** (`bones 11 -> 12`, `16 -> 17`): base mass `2.5` each, `boneRange = 0.45`, `YaxisOffset = 0.0`.
  - **Left & Right Hand** (`bones 12 -> 13`, `17 -> 18`): base mass `1.0` each, `boneRange = 0.30`, `YaxisOffset = 0.0`.
  - **Left & Right Thigh** (`bones 19 -> 20`, `23 -> 24`): base mass `7.0` each, `boneRange = 0.45`, `YaxisOffset = 0.0`.
  - **Left & Right Shin** (`bones 20 -> 21`, `24 -> 25`): base mass `5.0` each, `boneRange = 0.45`, `YaxisOffset = -1.5`.
  - **Left & Right Foot** (`bones 21 -> 22`, `25 -> 26`): base mass `2.0` each, `boneRange = 0.30`, `YaxisOffset = -1.0`.
- Total base mass = `105.0`; projected onto ground plane `Y = 0` with `circleCount = 10`, `circleRadius = 0.9` (`DesignDoll.CenterOfGravity..cctor` `0x0040c0b5`).

---

## 3. Skeleton, Joint Constraints & Mirroring

- **27-Bone Skeleton & Mesh** (`Content\model\baseModel.xnb` & `ModelSize.Recalculation` `0x00420b1c`, token `0x060001b6`):
  - `13,231` vertices, `25,986` triangles, base height `76.58` internal units = `158.0 cm` (`UserUnitRange = 2.0632 cm/unit`).
- **Joint Rotation Limits** — `DesignDoll.NewConstraint.CheckQuaternion` (`0x00436010`, token `0x06000305`), `Check` (`0x0043621c`, `0x004362ec`), `CheckCircle` (`0x004363ec`):
  - Pitch singularity guard: `1.39626348 rad` (`80.0°`).
  - Symmetric bone caps: `100°` (hips/shoulders), `75°`, `55°`, `50°`, `40°`, `30°` (spine segments).
  - Asymmetric head/neck limit (`0x00436010` IL_011f): Pitch `[-30°, +60°]`, Yaw `[-35°, +35°]` (per joint; neck+head combined `±70°`), Roll `[-60°, +60°]`.
  - Asymmetric Left/Right ankle limits (`bones 21, 25`, `0x00436010` IL_0084 & IL_00c9): Pitch `[-65°, +70°]`, Yaw `0°`, Roll `[-25°, +55°]` (L) / `[-55°, +25°]` (R).
  - Shoulder cone constraints (`0x00436010` IL_01a8 & IL_01d2): `CheckCircle(q, Normalize(±50, 0, 100) * 1.75)`.
- **Mirror Bone Pair Table** — `DesignDoll.Mirror..cctor` (`0x0043d1e4`, token `0x060004c4`):
  - Exact 9 pairs: `(9, 14)`, `(10, 15)`, `(11, 16)`, `(12, 17)`, `(13, 18)`, `(19, 23)`, `(20, 24)`, `(21, 25)`, `(22, 26)`.
- **Auto-Foot Ground Alignment** — `DesignDoll.AutoFoot.FitGroundAngle` (`0x004093f8`, token `0x0600006e`):
  - Projects ankle/toe axes onto `Y = 0` to keep feet level with the floor without floor penetration.

---

## 4. Studio Environment, Ground Grid & Lighting

- **Ground Grid** — `DesignDoll.Ground.Init` (`0x0043c1b4`, token `0x060004aa`):
  - `groundUnit = GroundGridSize (30.0) / UserUnitRange (2.0632) = 14.5405` units per cell.
  - `GroundGridCount = 40` cells (half-extent `groundUnit * 40 / 2 = 290.81` units).
  - Color: `ViewBackBorderColor = RGB(225, 231, 240)` with alpha `GroundAlpha1 = 0.30` (subdivision `0.5` step).
- **Planar Shadow Projection** — `DesignDoll.EffectAdmin.GetProjectionMatrix` (`0x004329b4`, token `0x060002cb`):
  - `M = I - n * n^T` (orthogonal projection onto plane with unit normal `n`).
- **Lighting & Presets** (`Interface.IniSettings` & `Data\effect\*.nef`):
  - `MainLightDir = (0.5477864, 0.619898856, 0.561832249)`.
  - Radial studio backdrop: `RGB(162, 159, 155)` -> `RGB(49, 52, 57)` -> `RGB(10, 12, 14)`, radius `0.7`.
  - 12 material presets directly deserialized from `Data\effect\*.nef` (`Studio`, `Skin1`, `Skin2`, `Skin4`, `Skin5`, `mat1`, `Simple/Clay`, `Bronze`, `Gold`, `Metal1`, `Plastic1`, `Glass`).
  - Target FPS: `60`, Undo minimum depth: `10` (extended to `30`).
