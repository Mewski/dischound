import { $ } from "bun";
import { cp, rm } from "node:fs/promises";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const source = join(root, "dischound");
const vencord = join(root, ".vencord");
const target = join(vencord, "src", "plugins", "dischound");
const fix = process.argv.includes("--fix");

if (await Bun.file(join(vencord, "package.json")).exists()) {
    await $`git -C ${vencord} pull --ff-only --quiet`;
} else {
    await $`git clone --depth 1 --quiet https://github.com/Vendicated/Vencord ${vencord}`;
}
await $`pnpm install --frozen-lockfile --silent`.cwd(vencord);

await rm(target, { recursive: true, force: true });
await cp(source, target, { recursive: true });

try {
    await $`pnpm exec oxlint ${fix ? ["--fix"] : []} src/plugins/dischound`.cwd(vencord);
    if (fix) await cp(target, source, { recursive: true });
    await $`pnpm test:ts`.cwd(vencord);
    await $`pnpm build`.cwd(vencord);
} finally {
    await rm(target, { recursive: true, force: true });
}
