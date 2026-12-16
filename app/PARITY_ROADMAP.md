# DesignDoll parity: gap analysis and delivery plan

This document tracks parity against the features described on the official DesignDoll product page. It is a product roadmap, not a claim of full compatibility. The reference page describes DesignDoll 6.1 and features including finger controllers, model synthesis, external-model binding/import and export, 3D painting, reusable pose/body/hand libraries, and Doll-Atelier sharing.

## Current prototype coverage

Based on the current source tree and `app/README.md`:

| Capability | Prototype status | Next step |
|---|---|---|
| Human model, morphing, proportions | Implemented | Compare morph ranges and region behavior against custom user workflows. |
| FK/IK posing and multi-model scenes | Implemented | 12 pose presets, 90° Mini-View, FK rotation gizmos, duplicate/multi-model support. |
| Camera perspective, composition guides, box grids | Implemented | All 5 projection modes, guides, XYZ triad, behavioral tests passing. |
| Lighting, materials, shadows, effects | Implemented | All 17 `.nef` presets + live `EffectWindow` shader editor + Light Sphere. |
| Pose/body/hand libraries | Implemented | Persistent `library/user_library.ddl` with Pose/Body/Hand tabs, search, save/apply/delete. |
| Save/load and interchange | Implemented (`DOLL_SCENE_V2`) | Multi-model V2 format (with V1 backward compat) + automated round-trip test passing. |
| OBJ export and external model import/bone binding | Implemented | Wavefront `.obj` export, external `.obj` prop import, handheld presets, bone parenting (Hand/Head/Chest). |
| Finger controller | Implemented (`handModel.xnb`) | 22-bone 5-finger articulated rig with live 3D hand viewport, 10 presets, per-finger curl/spread, L↔R mirroring. |
| 3D painting / per-model annotations | Implemented (`SketchTag`) | Möller–Trumbore mesh raycast, bone-attached strokes, brush/eraser, draw-through mode. |
| Model synthesis / blending | Implemented (`Synthesis`) | Interactive 4-corner 2D blending pad interpolating proportions and morphs in real time. |
| Doll-Atelier upload/sharing | Out of scope (online service) | Separate cloud integration requiring explicit user credentials/API terms. |
| Folders, memo/tag organization | Implemented | Editable model names, folder/group labels, and multiline memos persisted in V2 saves. |

“Partial” means related features are described or present in the prototype, not that they have been verified to match DesignDoll. “Gap/unclear” means no reliable implementation evidence was found in the inspected source/docs; it may require further investigation.

## Engineering milestones

1. **Reliability:** make binary asset parsing fallible and validate lengths, indices, numeric values, skeleton parents, and weights. Add unit tests for malformed/truncated inputs.
2. **Project foundation:** introduce a versioned scene/model file format with migrations, autosave/recovery, and round-trip tests. Keep user-created data separate from bundled assets.
3. **Parity vertical slices:** prioritize (a) finger posing, (b) libraries and reusable data, (c) import/export, then (d) painting and synthesis. Each slice should include UI, persistence, tests, and documented limitations.
4. **Quality:** run formatting, tests, self-test, and platform builds in CI; add regression scenes and image comparisons for rendering/camera behavior.
5. **Compatibility audit:** compare workflows against the licensed reference application using user-provided examples. Do not copy proprietary code or redistribute original game/application assets without permission.

## Definition of parity

A feature is not considered at parity merely because a similarly named control exists. It needs a reproducible workflow, persistence where applicable, error handling, automated regression coverage, and a written list of behavioral differences. Full parity is a substantial product effort and cannot be established by this roadmap alone.
