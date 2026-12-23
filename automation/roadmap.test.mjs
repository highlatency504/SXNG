import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import test from "node:test";

const besideLab = fileURLToPath(new URL("../../SXNG", import.meta.url));
const root = resolve(process.env.SXNG_ROOT || besideLab);
const { Roadmap, locateTask, validate } = await import(pathToFileURL(resolve(root, ".github/scripts/roadmap.mjs")));
const manifest = JSON.parse(await readFile(resolve(root, ".github/roadmap.json"), "utf8"));
const lifecycleManifest = {
  ...manifest,
  items: manifest.items.map(item => item.id.startsWith("B01.")
    ? { ...item, initiallyDone: false }
    : item),
};

class GitHubFixture {
  labels = new Map();
  issues = [];
  pulls = [];
  comments = [];
  unassignable = new Set();

  constructor(roadmapManifest = lifecycleManifest) {
    this.roadmap = new Roadmap(roadmapManifest, this.request.bind(this));
  }

  task(id) {
    return this.issues.find(issue => issue.body.includes("<!-- sxng:item:" + id + " -->"));
  }

  claim(issue, login, body = "/claim", type = "User") {
    return this.roadmap.reconcile("issue_comment", {
      issue: { number: issue.number },
      comment: { body, user: { login, type } },
    });
  }

  async request(method, path, body) {
    if (method === "GET" && path.startsWith("/labels?")) return structuredClone([...this.labels.values()]);
    if (method === "POST" && path === "/labels") {
      this.labels.set(body.name, body);
      return body;
    }
    if (method === "GET" && path.startsWith("/issues?")) {
      return structuredClone(this.issues.filter(issue => issue.labels.includes("roadmap")));
    }
    if (method === "POST" && path === "/issues") {
      const issue = { ...body, number: this.issues.length + 1, state: "open", assignees: [] };
      this.issues.push(issue);
      return structuredClone(issue);
    }
    if (method === "GET" && path.startsWith("/pulls?")) {
      const query = new URLSearchParams(path.split("?")[1]);
      return structuredClone(this.pulls.filter(pull => pull.state === query.get("state") &&
        (!query.has("base") || (pull.base?.ref ?? "main") === query.get("base"))));
    }
    const match = /^\/(issues|pulls)\/(\d+)(?:\/([^/]+)(?:\/(.+))?)?$/.exec(path);
    assert.ok(match, method + " " + path);
    const [, , number, resource, qualifier] = match;
    const record = [...this.issues, ...this.pulls].find(item => item.number === Number(number));
    assert.ok(record, path);
    if (method === "GET") return structuredClone(record);
    if (method === "PATCH" && !resource) return structuredClone(Object.assign(record, body));
    if (resource === "labels" && method === "POST") {
      for (const label of body.labels) assert.ok(this.labels.has(label), label);
      record.labels = [...new Set([...record.labels, ...body.labels])];
      return structuredClone(record.labels);
    }
    if (resource === "labels" && method === "DELETE") {
      record.labels = record.labels.filter(label => label !== decodeURIComponent(qualifier));
      return undefined;
    }
    if (resource === "assignees" && method === "POST") {
      const [login] = body.assignees;
      if (!this.unassignable.has(login)) record.assignees.push({ login });
      return structuredClone(record);
    }
    if (resource === "assignees" && method === "DELETE") {
      record.assignees = record.assignees.filter(user => !body.assignees.includes(user.login));
      return structuredClone(record);
    }
    if (resource === "comments" && method === "POST") {
      this.comments.push({ number: record.number, body: body.body });
      return {};
    }
    assert.fail(method + " " + path);
  }
}

test("Manifest and pull request references", () => {
  validate(manifest);
  assert.throws(() => validate({ ...manifest, items: [...manifest.items, manifest.items[0]] }), /Duplicate or invalid identifier/);
  assert.equal(locateTask("Delivery\r\nCloses #4\r\n"), 4);
  assert.equal(locateTask("Refs #4\nCloses #5"), undefined);
  assert.equal(locateTask("Closes other/repository#4"), undefined);
});

test("Published manifest seeds verified milestones and dependency gates", async () => {
  const github = new GitHubFixture(manifest);
  await github.roadmap.seed();
  for (const id of ["B00", "B01", "B01.1", "B01.2", "B01.3"]) {
    assert.equal(github.task(id).state_reason, "completed", id);
    assert.ok(github.task(id).labels.includes("status: done"), id);
  }
  for (const id of ["B02", "B03.1", "B03.2", "B03.3", "B04.1", "B06.1", "B07.1"]) {
    assert.ok(github.task(id).labels.includes("status: ready"), id);
  }
  for (const id of ["B03.4", "B05", "B06.3", "B07.4"]) {
    assert.ok(github.task(id).labels.includes("status: blocked"), id);
  }
});

test("Idempotent seeding and initial dependencies", async () => {
  const github = new GitHubFixture();
  await github.roadmap.seed();
  await github.roadmap.seed();
  assert.equal(github.issues.length, manifest.items.length);
  for (const label of ["roadmap", "block: B01", "area: gpu", "status: blocked", "needs: claim", "needs: triage"]) assert.ok(github.labels.has(label), label);
  assert.equal(github.task("B00").state_reason, "completed");
  assert.ok(github.task("B01.1").labels.includes("status: ready"));
  assert.ok(github.task("B01.2").labels.includes("status: blocked"));
  assert.match(github.task("B01").body, /## Tasks/);
});

test("Exclusive claims, dependencies and release", async () => {
  const github = new GitHubFixture();
  await github.roadmap.seed();
  const ready = github.task("B01.1");
  const blocked = github.task("B01.2");
  await github.claim(ready, "worker", "/claim\ncontent");
  await github.claim(ready, "machine", "/claim", "Bot");
  await github.claim(github.task("B01"), "worker");
  await github.claim(blocked, "worker");
  assert.deepEqual(blocked.assignees, []);
  assert.match(github.comments.at(-1).body, /B01\.1/);
  await github.claim(ready, "worker");
  await github.claim(ready, "worker");
  await github.claim(ready, "second");
  await github.claim(ready, "second", "/unclaim");
  assert.deepEqual(ready.assignees, [{ login: "worker" }]);
  assert.ok(ready.labels.includes("status: claimed"));
  await github.claim(ready, "worker", "/unclaim");
  assert.ok(ready.labels.includes("status: ready"));
  github.unassignable.add("second");
  await github.claim(ready, "second");
  assert.deepEqual(ready.assignees, []);
  assert.match(github.comments.at(-1).body, /did not allow this assignment/);
});

test("Pull request labels, epic completion and dependency release", async () => {
  const github = new GitHubFixture();
  await github.roadmap.seed();
  const issue = github.task("B01.1");
  await github.claim(issue, "worker");
  const pull = { number: manifest.items.length + 1, state: "open", draft: true, user: { login: "worker" }, body: "Closes #" + issue.number, labels: ["custom"] };
  github.pulls.push(pull);
  await github.roadmap.reconcile();
  assert.ok(pull.labels.includes("status: draft"));
  assert.ok(pull.labels.includes("block: B01"));
  assert.ok(pull.labels.includes("custom"));
  pull.draft = false;
  await github.roadmap.reconcile();
  assert.ok(issue.labels.includes("status: review"));
  await github.claim(issue, "worker", "/unclaim");
  assert.deepEqual(issue.assignees, [{ login: "worker" }]);

  pull.state = "closed";
  pull.merged = true;
  issue.state = "closed";
  issue.state_reason = "completed";
  await github.roadmap.reconcile("pull_request_target", { pull_request: { number: pull.number } });
  assert.ok(pull.labels.includes("status: done"));
  assert.ok(github.task("B01.2").labels.includes("status: ready"));
  for (const id of ["B01.2", "B01.3"]) {
    Object.assign(github.task(id), { state: "closed", state_reason: "completed" });
  }
  await github.roadmap.reconcile();
  assert.equal(github.task("B01").state_reason, "completed");
  assert.ok(github.task("B02").labels.includes("status: ready"));
  assert.ok(github.task("B03").labels.includes("status: ready"));

  Object.assign(issue, { state: "open", state_reason: null });
  await github.roadmap.reconcile();
  assert.equal(github.task("B01").state, "open");
  assert.ok(github.task("B02").labels.includes("status: blocked"));
});

test("Unclaimed pull request and generic issue", async () => {
  const github = new GitHubFixture();
  await github.roadmap.seed();
  const task = github.task("B01.1");
  const pull = { number: manifest.items.length + 1, state: "open", draft: false, user: { login: "other" }, body: "Refs #" + task.number, labels: [] };
  github.pulls.push(pull);
  const generic = { number: manifest.items.length + 2, state: "open", assignees: [], labels: [], body: "Issue" };
  github.issues.push(generic);
  await github.roadmap.reconcile("issues", { action: "opened", issue: { number: generic.number } });
  assert.ok(pull.labels.includes("needs: claim"));
  assert.ok(task.labels.includes("status: ready"));
  assert.ok(generic.labels.includes("needs: triage"));

  pull.body = "No task reference";
  await github.roadmap.reconcile();
  assert.ok(pull.labels.includes("needs: issue"));
  assert.ok(!pull.labels.includes("block: B01"));
});

test("CI reconciliation and closed pull requests", { skip: !manifest.items.some(item => item.id === "B03.1") }, async () => {
  const github = new GitHubFixture();
  await github.roadmap.seed();
  const task = github.task("B01.1");
  const merged = { number: manifest.items.length + 1, state: "closed", merged_at: "2026-01-01T00:00:00Z", user: { login: "worker" }, body: "Refs #" + task.number, labels: ["status: review"] };
  const closed = { number: manifest.items.length + 2, state: "closed", merged_at: null, user: { login: "worker" }, body: "Refs #" + task.number, labels: ["status: draft"] };
  github.pulls.push(merged, closed);
  await github.roadmap.reconcile("workflow_run", { workflow_run: { id: 1 } });
  assert.ok(merged.labels.includes("status: done"));
  assert.ok(closed.labels.includes("status: closed"));
  assert.ok(!closed.labels.includes("status: draft"));
});

test("Lab pull requests: labels, assignment and product review", async () => {
  const github = new GitHubFixture();
  await github.roadmap.seed();
  const task = github.task("B01.1");
  await github.claim(task, "worker");
  const labPull = { number: manifest.items.length + 1, state: "open", draft: true, base: { ref: "lab" }, user: { login: "worker" }, body: "Refs #" + task.number, labels: ["custom"] };
  const foreignLabPull = { ...labPull, number: manifest.items.length + 2, draft: false, user: { login: "other" }, labels: [] };
  const unrelated = { ...labPull, number: manifest.items.length + 3, base: { ref: "experimental" }, labels: [] };
  github.pulls.push(labPull, foreignLabPull, unrelated);
  await github.roadmap.reconcile("workflow_run", { workflow_run: { id: 2 } });
  for (const label of ["block: B01", "area: engine", "status: draft", "custom"]) assert.ok(labPull.labels.includes(label), label);
  assert.ok(foreignLabPull.labels.includes("needs: claim"));
  assert.deepEqual(unrelated.labels, []);

  labPull.draft = false;
  await github.roadmap.reconcile("workflow_run", { workflow_run: { id: 3 } });
  assert.ok(labPull.labels.includes("status: review"));
  assert.ok(task.labels.includes("status: claimed"));
  assert.ok(!task.labels.includes("status: review"));
  await github.claim(task, "worker", "/unclaim");
  assert.deepEqual(task.assignees, [{ login: "worker" }]);
  assert.match(github.comments.at(-1).body, /open PR/);

  const mainPull = { ...labPull, number: manifest.items.length + 4, base: { ref: "main" }, labels: [] };
  github.pulls.push(mainPull);
  await github.roadmap.reconcile();
  assert.ok(task.labels.includes("status: review"));

  Object.assign(labPull, { state: "closed", merged_at: "2026-01-02T00:00:00Z" });
  Object.assign(foreignLabPull, { state: "closed", merged_at: null });
  Object.assign(mainPull, { state: "closed", merged_at: null });
  await github.roadmap.reconcile("workflow_run", { workflow_run: { id: 4 } });
  assert.ok(labPull.labels.includes("status: done"));
  assert.ok(!labPull.labels.includes("status: review"));
  assert.ok(foreignLabPull.labels.includes("status: closed"));
  assert.ok(mainPull.labels.includes("status: closed"));
  assert.equal(task.state, "open");
  assert.ok(task.labels.includes("status: claimed"));
  await github.claim(task, "worker", "/unclaim");
  assert.deepEqual(task.assignees, []);
  assert.ok(task.labels.includes("status: ready"));
});
