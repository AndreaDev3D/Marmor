/** `marmor-3d skills`: the guides for AI agents that ship with the package, listed, printed or installed. */

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const TOPICS = ["modeling", "organic", "animals", "feathers", "plants", "reference", "topology", "uv", "texturing", "environments", "game-assets",
  "hard-surface", "vehicles", "weapons-props", "characters", "faces", "hair", "facial-hair", "materials",
  "rendering", "animation", "modular-kits", "film-assets", "engines", "performance"];

/** The core skill lives at the root of the package, the others in `skills/`. */
export const SKILLS = ["marmor", ...TOPICS.map((t) => `marmor-${t}`)];

export function skillText(name) {
  const rel = name === "marmor" ? "../SKILL.md" : `../skills/${name}/SKILL.md`;
  return readFileSync(new URL(rel, import.meta.url), "utf-8");
}

/** The first sentence of a skill's description. */
function summary(text) {
  return (/^description: (.*)$/m.exec(text)?.[1] ?? "").split(". ")[0];
}

/** Claude Code looks in `.claude/skills`, most other agents in `.agents/skills`. */
function install(dir = existsSync(".claude") ? ".claude/skills" : ".agents/skills") {
  for (const name of SKILLS) {
    mkdirSync(join(dir, name), { recursive: true });
    writeFileSync(join(dir, name, "SKILL.md"), skillText(name));
  }
  return `OK: ${SKILLS.length} skills installed in ${dir}\nStart a new agent session there so that it finds them.`;
}

/** Run the subcommand on what follows `skills`; throws on a usage mistake. */
export function runSkills(args) {
  if (args.length === 0) {
    const rows = SKILLS.map((n) => `  ${n.padEnd(20)} ${summary(skillText(n))}`);
    return `Skills for AI agents (read one: marmor-3d skills NAME; install all: marmor-3d skills --install):\n${rows.join("\n")}`;
  }
  if (args[0] === "--install" && args.length <= 2 && !args[1]?.startsWith("-")) return install(args[1]);
  if (args.length === 1 && !args[0].startsWith("-")) {
    const name = SKILLS.find((n) => n === args[0] || n === `marmor-${args[0]}`);
    if (name) return skillText(name).trimEnd();
    throw new Error(`unknown skill '${args[0]}' (one of ${SKILLS.join(", ")})`);
  }
  throw new Error("usage: marmor-3d skills [NAME] | marmor-3d skills --install [DIR]");
}
