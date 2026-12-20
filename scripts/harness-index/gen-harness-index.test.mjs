import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { describe, it } from "node:test";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const generator = path.join(repoRoot, "scripts/gen-harness-index");

function run(args, env, cwd = repoRoot) {
  return spawnSync(process.execPath, [generator, ...args], {
    cwd,
    encoding: "utf8",
    env: { ...process.env, ...env },
  });
}

function git(cwd, args) {
  const result = spawnSync("git", args, { cwd, encoding: "utf8" });
  if (result.status !== 0) {
    throw new Error(`git ${args.join(" ")} failed: ${result.stderr}`);
  }
  return result.stdout.trim();
}

function write(file, contents) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, contents);
}

function makeFixture() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "harness-index-"));
  git(root, ["init"]);
  git(root, ["config", "user.email", "dev@example.com"]);
  git(root, ["config", "user.name", "Dev"]);
  write(
    path.join(root, "catalog/harness-plugins.json"),
    `${JSON.stringify({ plugins: [] }, null, 2)}\n`,
  );
  write(
    path.join(root, "catalog/harness-plugins/demo/package.json"),
    `${JSON.stringify(
      {
        name: "dsh-plugin-demo",
        version: "1.0.0",
        description: "Demo harness plugin",
        engines: { dsh: ">=0.3.0-rc.1" },
        dsh: { bundle: { patch: "./cordis.patch.yml" } },
      },
      null,
      2,
    )}\n`,
  );
  write(path.join(root, "catalog/harness-plugins/demo/cordis.patch.yml"), "[]\n");
  git(root, ["add", "."]);
  git(root, ["commit", "-m", "add demo plugin"]);
  return root;
}

describe("gen-harness-index", () => {
  it("writes a format-1 index that --check accepts", () => {
    const root = makeFixture();
    const env = {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    };
    const wrote = run([], env, root);
    assert.equal(wrote.status, 0, wrote.stderr);
    const index = JSON.parse(fs.readFileSync(path.join(root, "catalog/index.json"), "utf8"));
    assert.equal(index.format, 1);
    assert.equal(index.plugins[0].name, "dsh-plugin-demo");
    assert.equal(index.plugins[0].versions[0].source.path, "catalog/harness-plugins/demo");
    assert.match(index.plugins[0].versions[0].source.commit, /^[0-9a-f]{40}$/);
    const checked = run(["--check"], env, root);
    assert.equal(checked.status, 0, checked.stderr);
  });

  it("fails --check when the committed index is stale", () => {
    const root = makeFixture();
    const env = {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    };
    assert.equal(run([], env, root).status, 0);
    const indexPath = path.join(root, "catalog/index.json");
    const index = JSON.parse(fs.readFileSync(indexPath, "utf8"));
    index.plugins[0].description = "changed without regenerating";
    fs.writeFileSync(indexPath, `${JSON.stringify(index, null, 2)}\n`);
    const checked = run(["--check"], env, root);
    assert.equal(checked.status, 1);
    assert.match(checked.stderr, /stale/);
  });

  it("fails --check when parseMarketIndex rejects the file", () => {
    const root = makeFixture();
    const env = {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    };
    assert.equal(run([], env, root).status, 0);
    fs.writeFileSync(path.join(root, "catalog/index.json"), `${JSON.stringify({ format: 2, plugins: [] }, null, 2)}\n`);
    const checked = run(["--check"], env, root);
    assert.equal(checked.status, 1);
    assert.match(checked.stderr, /parseMarketIndex/);
  });

  it("fails when a folder plugin omits engines.dsh", () => {
    const root = makeFixture();
    const manifestPath = path.join(root, "catalog/harness-plugins/demo/package.json");
    const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
    delete manifest.engines;
    fs.writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
    git(root, ["add", "."]);
    git(root, ["commit", "-m", "drop engines"]);
    const wrote = run([], {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    }, root);
    assert.equal(wrote.status, 1);
    assert.match(wrote.stderr, /engines\.dsh/);
  });

  it("fails when the plugin folder is dirty", () => {
    const root = makeFixture();
    fs.writeFileSync(path.join(root, "catalog/harness-plugins/demo/extra.txt"), "dirty\n");
    const wrote = run([], {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    }, root);
    assert.equal(wrote.status, 1);
    assert.match(wrote.stderr, /dirty/);
  });

  it("keeps --check green after an unrelated commit (squash-safe pin)", () => {
    const root = makeFixture();
    const env = {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    };
    assert.equal(run([], env, root).status, 0);
    git(root, ["add", "catalog/index.json"]);
    git(root, ["commit", "-m", "commit index"]);
    write(path.join(root, "README.md"), "later\n");
    git(root, ["add", "README.md"]);
    git(root, ["commit", "-m", "unrelated"]);
    const checked = run(["--check"], env, root);
    assert.equal(checked.status, 0, checked.stderr);
  });

  it("fails --check after plugin files change without regenerating", () => {
    const root = makeFixture();
    const env = {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    };
    assert.equal(run([], env, root).status, 0);
    git(root, ["add", "catalog/index.json"]);
    git(root, ["commit", "-m", "commit index"]);
    const manifestPath = path.join(root, "catalog/harness-plugins/demo/package.json");
    const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
    manifest.version = "1.0.1";
    fs.writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
    git(root, ["add", "."]);
    git(root, ["commit", "-m", "bump plugin"]);
    const checked = run(["--check"], env, root);
    assert.equal(checked.status, 1);
    assert.match(checked.stderr, /does not match pinned commit|stale/);
  });

  it("lists an npm plugin from harness-plugins.json", () => {
    const root = makeFixture();
    write(
      path.join(root, "catalog/harness-plugins.json"),
      `${JSON.stringify(
        {
          plugins: [
            {
              name: "@example/from-npm",
              version: "2.0.0",
              publishTimestamp: 1700000000,
              engines: { dsh: "*" },
              source: { type: "npm" },
              description: "External npm bundle",
            },
          ],
        },
        null,
        2,
      )}\n`,
    );
    git(root, ["add", "."]);
    git(root, ["commit", "-m", "register npm plugin"]);
    const env = {
      HARNESS_INDEX_ROOT: root,
      HARNESS_INDEX_GIT_URL: "https://github.com/example/demo-catalog",
    };
    const wrote = run([], env, root);
    assert.equal(wrote.status, 0, wrote.stderr);
    const index = JSON.parse(fs.readFileSync(path.join(root, "catalog/index.json"), "utf8"));
    const names = index.plugins.map((plugin) => plugin.name);
    assert.deepEqual(names, ["@example/from-npm", "dsh-plugin-demo"]);
    assert.equal(index.plugins[0].versions[0].source.type, "npm");
  });

  it("accepts the committed catalog in this repository", () => {
    const checked = run(["--check"], {});
    assert.equal(checked.status, 0, checked.stderr + checked.stdout);
  });
});
