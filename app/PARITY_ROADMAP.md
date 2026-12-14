# DesignDoll parity: gap analysis and delivery plan

This document tracks parity against the features described on the official DesignDoll product page. It is a product roadmap, not a claim of full compatibility. The reference page describes DesignDoll 6.1 and features including finger controllers, model synthesis, external-model binding/import and export, 3D painting, reusable pose/body/hand libraries, and Doll-Atelier sharing.

## Current prototype coverage

Based on the current source tree and `app/README.md`:

| Capability | Prototype status | Next step |
|---|---|---|
| Human model, morphing, proportions | Partial | Compare morph ranges, region behavior, and saved model fidelity against reference workflows. |
| FK/IK posing and multi-model scenes | Partial | Validate controller coverage, finger articulation, constraints, and per-model state. |
| Camera perspective, composition guides, box grids | Partial | Add behavioral tests for all projection modes and camera round-trips. |
| Lighting, materials, shadows, effects | Partial | Inventory effect parameters and add editable/custom presets. |
| Pose/body/hand libraries | Partial | Define a versioned user-library format, browse/apply workflows, and drag/drop. |
| Save/load and interchange | Gap/unclear | Design a versioned project format; add round-trip tests before claiming compatibility. |
| OBJ export and external model import/bone binding | Gap/unclear | Specify supported formats, topology/rig expectations, validation, and export tests. |
| Finger controller | Partial (aggregate hand shape only) | Current bundled skeleton has one terminal fingertip bone per hand; add true articulated digit bones/controllers and test posing and mirroring. |
| 3D painting / per-model annotations | Gap/unclear | Prototype UV/paint data persistence and brush interaction, then document limitations. |
| Model synthesis / blending | Gap/unclear | Define compatible model data and interpolation rules; test topology and morph continuity. |
| Doll-Atelier upload/sharing | Gap/unclear | Treat as a separate integration; require explicit user action and documented service/API terms. |
| Folders, memo/tag organization | Gap/unclear | Add scene hierarchy metadata and searchable organization if required for target workflows. |

“Partial” means related features are described or present in the prototype, not that they have been verified to match DesignDoll. “Gap/unclear” means no reliable implementation evidence was found in the inspected source/docs; it may require further investigation.

## Engineering milestones

1. **Reliability:** make binary asset parsing fallible and validate lengths, indices, numeric values, skeleton parents, and weights. Add unit tests for malformed/truncated inputs.
2. **Project foundation:** introduce a versioned scene/model file format with migrations, autosave/recovery, and round-trip tests. Keep user-created data separate from bundled assets.
3. **Parity vertical slices:** prioritize (a) finger posing, (b) libraries and reusable data, (c) import/export, then (d) painting and synthesis. Each slice should include UI, persistence, tests, and documented limitations.
4. **Quality:** run formatting, tests, self-test, and platform builds in CI; add regression scenes and image comparisons for rendering/camera behavior.
5. **Compatibility audit:** compare workflows against the licensed reference application using user-provided examples. Do not copy proprietary code or redistribute original game/application assets without permission.

## Definition of parity

A feature is not considered at parity merely because a similarly named control exists. It needs a reproducible workflow, persistence where applicable, error handling, automated regression coverage, and a written list of behavioral differences. Full parity is a substantial product effort and cannot be established by this roadmap alone.
