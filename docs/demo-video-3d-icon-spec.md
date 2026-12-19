# Haste demo video & 3D app icon (Baku)

Concise creative and technical spec for a **15–20s, X-ready** product clip plus a reusable **studio-lit 3D app icon** asset. **Instructions only** — implementation lives in Baku/Blender projects outside this repo.

## Reference

**[David Hill — 18s “Deadbolt” Baku demo](https://x.com/iamdavidhill/status/2134046541732356313)** — split layout, code-synced beats, physically reacting 3D hero. Match that pacing and clarity; retarget the story to Haste.

## Deliverables

| Asset | Notes |
| --- | --- |
| **X video** | 15–20s, 16:9 or 1:1 crop-safe center; H.264, high bitrate; captions burned in or sidecar SRT. |
| **3D app icon** | Master scene: glossy glass-bevel **squircle** + **matte sculpted focal** (hare / Mercury motif). Export stills (512–1024+) and rotate presets for store/marketing. |

## Visual format

- **Canvas:** Dark, subtle vertical gradient (charcoal → near-black). No busy UI chrome.
- **Layout:** **Split-screen** for the full runtime.
  - **Left (~45%):** Syntax-highlighted **code or CLI** snippet (real Haste commands or a minimal fictional shell). A **line-by-line highlight bar** (accent color) advances on each animation **beat** — same timing as voiceover and right-pane motion.
  - **Right (~55%):** **Studio-lit 3D Haste app icon** — squircle with glass bevel/refraction, inner matte sculpt (hare or pill glyph). The icon **reacts physically** to each beat: subtle squash/stretch, specular shifts, micro-parallax — not a flat logo wipe.

## Beat map (~18s total)

Six voiceover lines drive **six synced beats**. Each beat updates: highlight bar line, left-pane emphasis (optional faint zoom), right-pane **state**, camera, and lights.

| Beat | Time (approx.) | Voiceover | Right-pane state transition |
| --- | --- | --- | --- |
| 1 | 0–3s | **Hook** — problem (context switching, typing commands, losing focus). | Icon **dim / recessed**; cool fill light; icon reads “idle burden.” |
| 2 | 3–5s | **“Step one. Don’t.”** (blunt punchline — don’t leave the editor / don’t steal focus). | Brief **freeze** then highlight bar snaps to a “wrong path” line; icon **tightens** (compressed scale). |
| 3 | 5–7s | **“I’m Haste.”** | **Product reveal:** icon **glow** ramps (rim + subsurface on glass); squircle edges catch key light. |
| 4 | 7–11s | **Product beat 1** (e.g. hold-to-talk, on-device voice). | **Rotation / profile turn** (~35–45° Y); specular sweep across bevel. |
| 5 | 11–15s | **Product beat 2** (e.g. background commands, no focus steal). | **Particle or light burst** from focal sculpt (sparse, physical sparks or volumetric streak); settle damped. |
| 6 | 15–18s | **Product beat 3** (e.g. pill, agent, or “same words, different outcomes”). | **Return to rest** — front hero pose, warm key, soft floor reflection; hold 1s for logo read. |

### Example voiceover script (swap lines 4–6 to match ship messaging)

1. *You’re in flow — then every shortcut sends you somewhere else.*
2. *Step one. Don’t.*
3. *I’m Haste.*
4. *Talk on-device. Your mic never leaves your machine.*
5. *Brave tabs, Compi, the desktop — in the background.*
6. *One shortcut. Dictate or command. You stay put.*

Record ~18s total; tighten wording in edit if over 20s.

## Implementation notes (Baku)

- **Code-driven motion:** Express beat index, `frame`, easing (ease-in-out / overshoot), camera XYZ + lens, key/rim/fill intensities, icon rotation, glow mix, and particle spawn from **state variables** in Baku — not hand-keyed Blender F-curves for every iteration.
- **Single source of timing:** One timeline (beats → frame ranges). Left highlight bar and right icon read the same `beat` / `frame` API.
- **Icon rig:** Parent squircle glass and inner sculpt; physical reaction = scale + slight Z translate + normal-driven specular on beat edges.
- **Left pane:** Pre-render code cards or live text texture; highlight bar position = function of `beat` and line index.
- **Export:** Image sequence or direct MP4 from Baku preview; grade lightly (contrast, vignette) in post if needed.

## Render target

**`therig`** — Windows workstation, **RTX 4070 Ti Super**. Final beauty passes with **Cycles** (glass caustics acceptable at reduced samples + denoise) or **EEVEE Next** for faster iteration; pick per shot once look-dev locks. Keep preview iterations on EEVEE; ship GPU path on therig.

## Out of scope (this repo)

No Psychoscript/Python render scripts, Blender commit bundles, or generated media in `cloudboy-jh/haste`. Store Baku scenes and exports in your art pipeline or a separate tools repo.

## Checklist before posting to X

- [ ] Duration 15–20s; hook in first 2s.
- [ ] Split layout readable at mobile width (test 50% scale).
- [ ] Highlight bar visibly aligned to speech on every beat.
- [ ] Icon read identifiable without reading copy.
- [ ] End card / hold on rest pose ≥1s.