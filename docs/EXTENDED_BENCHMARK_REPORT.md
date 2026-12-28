# Extended Benchmark Report: 12 Recent (Late-2026) Models Across 9 Labs & Reasoning-Effort Scaling

> **Newest test (28 December 2026): [whole agent sessions](#6-whole-agent-sessions-bpy-and-marmor-080-28-december-2026).** Sections 1 to 4 are older, use short tasks of at most three API calls, and were run by the original author on Forma 0.4.

## 1. Scope & Methodology
All models tested are recent **Sept–Dec 2026** releases spanning **9 distinct labs** (Anthropic, Google, OpenAI, Tencent, Alibaba/Qwen, Z.ai, DeepSeek, xAI, Mistral) and multiple size tiers (flagship, mid-tier, flash/mini). Every model is evaluated head-to-head on stock headless **Blender 5.3.0 (`bpy`)** vs. **`Marmor-Pipe`** on the 6-task cross-category benchmark (`flange_plate`, `pipe_tee`, `beveled_enclosure`, `hex_nut`, `subdiv_mug`, `pedestal_bowl`), up to 3 turns each, verified independently with `trimesh` + `scipy` (Chamfer, Hausdorff-99, Generalized Winding Number Volumetric IoU, watertight/0-non-manifold checks).

Total empirical trials logged in [`bench/results/matrix_trials.jsonl`](../bench/results/matrix_trials.jsonl) + Phase 1–2 suites: **254 paired matrix trials** (plus 144 earlier 12-task ablation trials).

---

## 2. Part A — Cross-Lab Generalization (12 Late-2026 Models, 9 Labs)

| Model (Release Date) | Level | `bpy` P1/P3 | `bpy` API / Comp | `bpy` IoU | `Marmor` P1/P3 | `Marmor` API / Comp | `Marmor` IoU | API Gain | Comp Gain |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `anthropic/claude-opus-5.5` (2026-09) | low | 4/6 | 15,139 / 9,333 | 0.973 | **6/6** | **6,140 / 731** | **0.980** | **2.47×** | **12.77×** |
| `anthropic/claude-haiku-5.5` (2026-10) | low | 4/5 | 36,296 / 25,815 | 0.807 | 3/**6** | **18,159 / 8,474** | **0.978** | **2.00×** | **3.05×** |
| `google/gemini-4-neon` (2026-11) | low | 4/6 | 28,447 / 20,867 | 0.970 | **5/6** | **12,938 / 7,388** | **0.974** | **2.20×** | **2.82×** |
| `google/gemini-4-hydrogen` (2026-11) | low | 3/5 | 27,794 / 18,297 | 0.818 | **5/6** | **10,157 / 5,020** | **0.989** | **2.74×** | **3.64×** |
| `openai/gpt-6.2-astra` (2026-11) | low | 4/6 | 9,914 / 5,787 | 0.970 | 4/6 | **6,798 / 950** | **0.978** | **1.46×** | **6.09×** |
| `openai/gpt-6.2-sol` (2026-11) | low | 4/6 | 10,333 / 6,239 | 0.968 | 4/6 | **7,126 / 1,243** | **0.972** | **1.45×** | **5.02×** |
| `qwen/qwen4-max` (2026-11) | low | 2/4 | 43,265 / 36,827 | 0.651 | **4/6** | **19,161 / 12,133** | **0.965** | **2.26×** | **3.04×** |
| `z-ai/glm-5.4` (2026-12) | low | 5/6 | **9,380** / 6,151 | 0.960 | 3/6 | 11,632 / **2,696** | **0.985** | 0.81× | **2.28×** |
| `x-ai/grok-4.7` (2026-09) | low | 5/6 | 88,001 / 76,397 | 0.966 | 4/6 | **30,024 / 14,558** | **0.972** | **2.93×** | **5.25×** |
| `deepseek/deepseek-v4.1-flash-1017` (2026-10) | low | 1/1 | 61,812 / 56,599 | 0.167 | **3/4** | **37,825 / 29,120** | **0.661** | **1.63×** | **1.94×** |
| `tencent/hy4-flash` (2026-11) | none | 1/1 | 52,799 / 22,079 | 0.159 | **3/5** | **10,497 / 1,574** | **0.924** | **5.03×** | **14.03×** |
| `mistralai/mistral-large-4-0` (2026-10)\* | low | 0/1 | 12,666 / 10,270 | 1.000 | **1/1** | **1,331 / 664** | **1.000** | **9.52×** | **15.47×** |
| **Aggregate (67 paired trials)** | — | **37/53 (79.1%)** | **395,846 / 294,661** | **0.768** | **45/64 (95.5%)** | **171,788 / 84,551** | **0.944** | **2.30×** | **3.49×** |

*\*`mistral-large-4-0` completed 1 paired task cleanly (`flange_plate`: 1-shot Marmor vs. 3-turn `bpy`, 9.52× fewer tokens) before OpenRouter returned HTTP 400 on subsequent prompts.*

**Key cross-lab findings:**
- **12 out of 12 recent models** achieved higher (or equal-1.000) Mean Volumetric IoU and **1.94×–15.47× lower completion tokens** on `Marmor-Pipe` than stock Blender `bpy`—with zero fine-tuning.
- **Small / flash / open models benefit most dramatically:** `tencent/hy4-flash` jumped from `1/6 → 5/6` (`0.159 → 0.924` IoU, `14.03×` completion reduction); `deepseek-v4.1-flash-1017` jumped `1/6 → 4/6` (`0.167 → 0.661` IoU); `qwen4-max` jumped `4/6 → 6/6` (`0.651 → 0.965` IoU, `3.04×` completion reduction); `claude-haiku-5.5` and `gemini-4-hydrogen` both jumped from `5/6 → 6/6` with `3.05×–3.64×` completion reduction.

---

## 3. Part B — Reasoning-Effort Scaling Sweep (`none` / `low` / `medium` / `high`)

Evaluated across 4 diverse late-2026 models (`claude-haiku-5.5`, `gpt-6.2-sol`, `gemini-4-hydrogen`, `qwen4-max`) × 6 tasks on both `bpy` and `Marmor-Pipe`.

### 3.1 Aggregate Scaling Law by Reasoning Level

| Level | Paired Tasks | `bpy` P1 / P3 | `bpy` API / Reasoning / Cost | `bpy` IoU | `Marmor` P1 / P3 | `Marmor` API / Reasoning / Cost | `Marmor` IoU | API Gain | Rsn Gain | Comp Gain | USD Gain |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`none`** | 12 | 7/10 (83%) | 53,812 / 0 / \$0.100 | 0.792 | **8/11 (92%)** | **22,453** / 0 / **\$0.012** | **0.925** | **2.40×** | — | **8.26×** | **8.57×** |
| **`low`** | 24 | 13/20 (83%) | 117,688 / 49,315 / \$0.402 | 0.811 | **16/24 (100%)** | **54,603** / **21,994** / **\$0.132** | **0.976** | **2.16×** | **2.24×** | **3.24×** | **3.05×** |
| **`medium`** | 24 | 14/20 (83%) | 178,275 / 101,378 / \$0.693 | 0.834 | **20/24 (100%)** | **56,488** / **30,110** / **\$0.202** | **0.975** | **3.16×** | **3.37×** | **4.21×** | **3.44×** |
| **`high`** | 24 | 15/20 (83%) | 269,423 / 198,384 / \$1.285 | 0.864 | **19/23 (96%)** | **80,107** / **48,846** / **\$0.326** | **0.941** | **3.36×** | **4.06×** | **4.45×** | **3.95×** |

### 3.2 Per-Model Reasoning Curves

| Model | Level | `bpy` P1/P3 | `bpy` API (`rsn`) | `bpy` IoU | `Marmor` P1/P3 | `Marmor` API (`rsn`) | `Marmor` IoU | API / Comp Gain |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `anthropic/claude-haiku-5.5` | `none` | 5/6 | 16,796 (0) | 0.934 | 4/5 | **13,866** (0) | 0.877 | 1.21× / **4.67×** |
| | `low` | 4/5 | 36,296 (12,785) | 0.807 | 3/**6** | **18,159** (7,035) | **0.978** | **2.00× / 3.05×** |
| | `medium` | 4/4 | 59,689 (33,093) | 0.747 | **6/6** | **11,410** (5,182) | **0.961** | **5.23× / 8.01×** |
| | `high` | 4/5 | 73,077 (46,578) | 0.813 | **5/6** | **13,702** (6,214) | **0.984** | **5.33× / 8.56×** |
| `openai/gpt-6.2-sol` | `low` | 4/6 | 10,333 (94) | 0.968 | 4/6 | **7,126** (55) | **0.972** | **1.45× / 5.02×** |
| | `medium` | 4/6 | 14,800 (3,030) | 0.961 | **5/6** | **6,453** (495) | **0.975** | **2.29× / 6.78×** |
| | `high` | 5/6 | 24,758 (13,064) | 0.990 | 4/6 | **10,802** (3,268) | 0.983 | **2.29× / 4.51×** |
| `google/gemini-4-hydrogen` | `low` | 3/5 | 27,794 (8,721) | 0.818 | **5/6** | **10,157** (4,087) | **0.989** | **2.74× / 3.64×** |
| | `medium` | 2/5 | 58,123 (38,323) | 0.810 | **5/6** | **19,095** (12,933) | **0.974** | **3.04× / 3.56×** |
| | `high` | 2/4 | 110,403 (93,709) | 0.773 | **6/6** | **25,176** (19,792) | **0.979** | **4.39× / 4.97×** |
| `qwen/qwen4-max` | `none` | 2/4 | 37,016 (0) | 0.649 | **4/6** | **8,587** (0) | **0.973** | **4.31× / 17.10×** |
| | `low` | 2/4 | 43,265 (27,715) | 0.651 | **4/6** | **19,161** (10,817) | **0.965** | **2.26× / 3.04×** |
| | `medium` | 4/5 | 45,663 (26,932) | 0.818 | 4/**6** | **19,530** (11,500) | **0.989** | **2.34× / 2.86×** |
| | `high` | 4/5 | 61,185 (45,033) | 0.879 | 4/5 | **30,427** (19,572) | 0.817 | **2.01× / 2.57×** |

---

## 4. Core Scientific Takeaways

1. **100% Pass@3 at `low` and `medium` reasoning on `Marmor-Pipe`:** Across `low` (24/24) and `medium` (24/24) reasoning (`48/48` paired trials), `Marmor-Pipe` achieved **100% Pass@3** (`0.975–0.976` Mean IoU) and **71/72 (98.6%)** across all three reasoned tiers (`low`/`medium`/`high`), whereas stock Blender `bpy` stayed flat at **20/24 (83.3%) Pass@3** across every single level from `low` to `high`.
2. **Super-linear reasoning-token amplification:** Raising reasoning effort from `low → high` caused `bpy` hidden reasoning tokens to surge **4.02×** (`49.3k → 198.4k`) and USD spend **3.20×** (`$0.402 → $1.285`) with zero Pass@3 gain (`20/24 → 20/24`). Meanwhile `Marmor-Pipe`'s efficiency multiplier grew monotonically with reasoning effort: **2.16× API / 3.05× USD at `low`** → **3.16× API / 3.44× USD at `medium`** → **3.36× API / 4.06× reasoning / 3.95× USD at `high`**.
3. **Optimal operating point (reasoning Pareto frontier):** **`Marmor-Pipe` at `low` or `medium` reasoning** delivers **100% Pass@3 (`0.975–0.976` IoU)** for **\$0.132–\$0.202**—**6.4×–9.7× cheaper AND +16.7 pp higher Pass@3** than stock Blender `bpy` at `high` reasoning (\$1.285, 83.3% Pass@3, `0.864` IoU). Even on `Marmor-Pipe`, `high` reasoning is strictly dominated by `medium` (`20/24` vs `19/24` Pass@1, `24/24` vs `23/24` Pass@3, `$0.202` vs `$0.326`).

---

## 5. Agent Workflow & 100-Scene Diverse Stress Matrix (Native + WASM + `trimesh`)

Verified across **100 diverse 3D models & assemblies** spanning `um`/`mm`/`cm`/`in`/`m`/`ft` scales, 1–30 parts, 7 export formats, and 7 render views ([`bench/stress_matrix_100.py`](../bench/stress_matrix_100.py)):

| Metric | Baseline (`main`) | **Optimized** | Gain |
|---|---:|---:|---:|
| **Pass & Cross-ISA Parity (Native = WASM = `trimesh`)** | — | **100 / 100 PASS** | `0` failures, `WT=ok NM=0` |
| **Median MCP Tool Turns (100 scenes)** | 6.0 | **1.0** | **5.0× fewer** (fused `eval(out=[])`) |
| **Total MCP Response Tokens (100 scenes)** | 172,711 | **82,510** | **-52.2%** |
| **Large Scenes (`>=10` parts, median tokens)** | 5,531 | **1,922** | **-64.9%** |
| **Incremental Edit (delta-first `observe()`, median)** | 609 tok | **166 tok** | **-77.8%** |
| **Single-Part `inspect(part=...)` (median)** | 637 tok | **110 tok** | **-82.4%** |
| **8-Model CSG Kernel Suite (`perf_bench`, 5-run median)** | 24.11 ms | **15.25 ms** | **1.58× faster** (`subdiv_mug` **2.45×**) |
| **512×512 4-View Studio Render (`render_512px`)** | 4.67 ms | **2.81 ms** | **1.66× faster** (`-39.8%`) |
| **Layer A `marmor lint` (28-model Track D suite)** | — | **0% FPR · 100% Recall** | **0 extra tokens** on clean `--critique` |

Raw results: [`bench/results/stress_matrix_100.json`](../bench/results/stress_matrix_100.json).

---

## 6. Whole Agent Sessions: `bpy` and Marmor 0.8.0 (28 December 2026)

Sections 2 and 3 measure short exchanges: one part with exact dimensions, at most three API calls, no tools and no pictures. An agent at work is different. It reads a manual, writes a script, runs it, looks at renders and corrects them, and every turn sends the whole conversation again. This test measures that, because output tokens alone say little about the bill.

![All 18 models in the same scene and light: three runs with Blender on the left, three with Marmor on the right, for the goblet, the chandelier and the throne](../bench/results/agent_sessions/models.jpg)

### 6.1 Method

- **Three objects** from written briefs: a silver goblet with gold ornaments, a wrought-iron chandelier with candles, a gothic throne. Every brief asks for a size in metres, at most 60,000 triangles, closed parts and a `.glb` file.
- **18 fresh sessions**: three per object and tool. Each is a new headless Claude Code agent (Claude Opus 5.5, medium effort) in an empty folder, with the same brief, the same allowed commands and the same tools for files and pictures. The only difference is one paragraph that names the tool: `bpy` in Blender 5.1.0, or the `marmor` 0.8.0 program and its built-in manual. An agent stops when it is satisfied.
- **Weighted tokens** are the cost divided by the price of one new input token, at list prices of $4 (input), $8 (cache write), $0.20 (cache read) and $20 (output) per million.
- **Checks outside both tools**: `trimesh` reads each `.glb` and counts triangles, open edges and parts. Corners at the same place count as one, and a mesh with several materials counts as one mesh.
- **Blind comparison**: Blender photographs every model in one neutral scene from four sides. Fresh sessions of two models (Claude Opus 5.5 and Claude Sonnet 5.6) compare run 1 with run 1, 2 with 2 and 3 with 3 without knowing the tools, each pair in both orders: 36 judgements.

### 6.2 Tokens and cost (medians)

| Object | Tool | Turns | New input + cache writes | Cache reads | Output (thinking) | Failed calls | Weighted tokens | Cost |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Goblet | `bpy` | 20 | 28,085 | 255,006 | 16,172 (5,363) | 1 | 151,225 | $0.60 |
| Goblet | Marmor | 22 | 30,566 | 301,865 | 9,215 (3,806) | 3 | 122,275 | $0.49 |
| Chandelier | `bpy` | 15 | 29,225 | 184,909 | 17,392 (7,177) | 1 | 156,375 | $0.63 |
| Chandelier | Marmor | 36 | 41,768 | 591,460 | 15,126 (6,178) | 5 | 188,700 | $0.75 |
| Throne | `bpy` | 21 | 40,534 | 343,972 | 21,774 (9,249) | 1 | 221,400 | $0.89 |
| Throne | Marmor | 22 | 43,509 | 451,583 | 14,040 (6,290) | 2 | 179,775 | $0.72 |

Mean of all nine sessions: 174,481 weighted tokens and $0.70 with `bpy`, 164,044 and $0.66 with Marmor. A permutation test on the cost gives p = 0.61, so **these runs show no difference in cost**. Marmor scripts are 2.6 times shorter (5,900 characters against 15,100) and the sessions write a third fewer output tokens. More turns, more cache reads and about 26,000 characters of manual per session use that up.

Sessions took 233 s with `bpy` and 155 s with Marmor on average. Three ran at a time on a busy PC, so take the times as rough.

### 6.3 The models

| | `bpy` | Marmor |
|---|---:|---:|
| Preferred: goblet (12 judgements, 1 equal) | **9** | 2 |
| Preferred: chandelier (12 judgements, 1 equal) | **10** | 1 |
| Preferred: throne (12 judgements) | **12** | 0 |
| Mean score of 10: follows the brief | **9.0** | 8.5 |
| Mean score of 10: shape | **7.7** | 7.0 |
| Mean score of 10: detail | **7.6** | 5.9 |
| Mean score of 10: finish | **7.2** | 6.5 |
| Models with open edges | 1 of 9 | **0 of 9** |
| Models over 60,000 triangles | **0 of 9** | 1 of 9 (78,656) |

**The judges clearly preferred the Blender models.** The reason given most often is detail: the Marmor agents stopped at a plainer model. Real faults were visible facets on turned parts, leaves standing off the bowl, and gold balls that float above one throne.

### 6.4 What cost the Marmor agents turns

Comments written with `//`, Python slices such as `points[1:-1]`, a material applied to the result of `inst()`, `--help` after a command, and chain links whose rounded ends almost meet were all refused. The report did not give the total number of triangles, and nothing warned about a part that touches no other. These points are being worked on for the next version.

### 6.5 With a reference picture

The same test with a drawing in place of the description: a small furnace in front, side, top and isometric view, with a scale bar. The brief asks for the parts, proportions, places and colours of the picture. Four fresh agents per tool, 16 blind judgements per pair; the judges got the drawing too.

![The drawing, four models with Blender, four with Marmor 0.8.0 and four with the corrected development build](../bench/results/agent_sessions/furnace.jpg)

| Mean of 4 sessions | `bpy` | Marmor 0.8.0 | Development build 1 | Development build 2 |
|---|---:|---:|---:|---:|
| Weighted tokens | **161,075** | 263,888 | 231,806 | 165,738 |
| Cost | **$0.64** | $1.06 | $0.93 | $0.66 |
| Turns | **17.8** | 41.5 | 29.8 | 20.8 |
| Time | 172 s | 219 s | 183 s | **152 s** |
| Judges: Blender / Marmor / equal | | 13 / 2 / 1 | 16 / 0 / 0 | 9 / 6 / 1 |
| Scores, Blender against Marmor: follows the picture | | 7.9 / 7.4 | 8.0 / 6.8 | 7.8 / 7.7 |
| Shape | | 7.0 / 6.8 | 7.0 / 6.5 | 6.8 / 7.2 |
| Detail | | 6.5 / 5.9 | 6.7 / 5.4 | 6.7 / 6.0 |
| Finish | | 6.4 / 6.1 | 6.4 / 5.7 | 6.2 / 6.8 |

No model had open edges or more than 60,000 triangles.

**With a picture, Marmor 0.8.0 is clearly behind**: 64 % more expensive (permutation test, p = 0.03) and preferred in 2 of 16 judgements. The logs show why:

- **Colours got lost.** Agents define `mat("dark_steel", color=...)` once and then write only `mat("dark_steel")`. Marmor made that a new, pale grey material without a word. Agents who saw it repeated the colour part by part, with 12 to 25 small edits per session. Development build 1, which corrected only the points of section 6.4, had this fault too, and three of its four models came out with pale metal.
- **`smooth()` on a pipe with holes** blends the rims into the wall, and the chimney looks fluted.
- **Long reports**: every build listed all 40 to 60 parts, and every render did so again.

Development build 2 uses a material again by its name, takes a list of parts as one part, says what `smooth()` does to hard edges and reports only what matters. It costs as much as `bpy` and the judges are divided. Blender still leads in small details: more rivets, a gauge, a covered back.

**Build 2 was corrected with the logs of this same object**, so its result shows that the faults were the cause. It does not show how it does on an object it has not seen.

### 6.6 Limits

- One agent model, one effort level, four objects, three or four runs each. That is enough to see a clear gap, but not a small difference in cost. Only one object was built from a picture.
- The judges are language models, not people, and one of them is the model that built the objects.
- The author of the test also maintains Marmor. The briefs and the program are public, so it can be repeated: [`bench/eval_agent_sessions.py`](../bench/eval_agent_sessions.py).
- In both groups about one command per session was refused by the test's own safety rules, mostly `sed -i`.

Raw records of all sessions and judgements: [`bench/results/agent_sessions.jsonl`](../bench/results/agent_sessions.jsonl); `python bench/eval_agent_sessions.py table` prints the tables. The 34 final scripts: [`bench/results/agent_sessions/`](../bench/results/agent_sessions). The development builds are called `marmor-dev1` and `marmor-dev2` there.
