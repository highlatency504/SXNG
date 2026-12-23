import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";

const source = new URL("../roadmap.json", import.meta.url);
const linksStart = "<!-- sxng:links:start -->";
const linksEnd = "<!-- sxng:links:end -->";
const statuses = ["ready", "blocked", "claimed", "draft", "review", "done", "closed"];
const areas = ["engine", "storage", "gpu", "ui", "compat", "infra"];

function blockOf(id) {
  return id.split(".")[0];
}

export function validate(manifest) {
  const seen = new Map();
  for (const item of manifest.items) {
    if (!/^(ROADMAP|B\d\d(?:\.\d+)?)$/.test(item.id) || seen.has(item.id)) {
      throw new Error("Duplicate or invalid identifier: " + item.id);
    }
    if (!["index", "epic", "task"].includes(item.kind) || !item.title || !item.summary) {
      throw new Error("Incomplete definition: " + item.id);
    }
    if ((item.kind === "index") !== (item.id === manifest.root) ||
        (item.kind !== "index" && !["index", "epic"].includes(seen.get(item.parent)?.kind))) {
      throw new Error("Invalid parent or root: " + item.id);
    }
    if ((item.areas ?? []).some(area => !areas.includes(area)) ||
        (item.after ?? []).some(id => !["task", "epic"].includes(seen.get(id)?.kind) || id === item.parent)) {
      throw new Error("Invalid area or dependency: " + item.id);
    }
    if (item.kind === "task" && !item.acceptance?.length) {
      throw new Error("Missing acceptance criteria: " + item.id);
    }
    seen.set(item.id, item);
  }
  if (!seen.has(manifest.root)) throw new Error("Missing the index issue");
}

function labelDefinitions(items) {
  const definitions = [
    ["roadmap", "5319e7", "SXNG roadmap item"],
    ["type: index", "c5def5", "Roadmap index"],
    ["type: epic", "c5def5", "Epic with subtasks"],
    ["type: task", "c5def5", "Claimable roadmap task"],
    ["needs: issue", "d93f0b", "Missing a reference to a roadmap task"],
    ["needs: claim", "d93f0b", "The pull request author must claim the task"],
    ["needs: triage", "fbca04", "New issue awaiting triage"],
  ];
  const colors = ["0e8a16", "b60205", "1d76db", "e4e669", "fbca04", "5319e7", "6e7781"];
  statuses.forEach((name, i) => definitions.push(["status: " + name, colors[i], "Workflow status: " + name]));
  for (const area of areas) {
    definitions.push(["area: " + area, "bfdadc", "Work area: " + area]);
  }
  const blocks = new Set([...items].filter(item => item.kind !== "index").map(item => blockOf(item.id)));
  for (const block of blocks) {
    definitions.push(["block: " + block, "d4c5f9", "Roadmap block " + block]);
  }
  return definitions;
}

function scopeLabels(item) {
  if (item.kind === "index") return [];
  return ["block: " + blockOf(item.id), ...(item.areas ?? []).map(area => "area: " + area)];
}

function done(issue) {
  return issue?.state === "closed" && issue.state_reason === "completed";
}

function isAssignee(issue, login) {
  return (issue.assignees ?? []).some(user => user.login.toLowerCase() === login.toLowerCase());
}

export function locateTask(body) {
  const references = (body ?? "").matchAll(/^[ \t]*(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?|refs?)[ \t]+#([1-9]\d*)[ \t]*\r?$/gim);
  const candidates = new Set(Array.from(references, match => Number(match[1])));
  if (candidates.size !== 1) return undefined;
  const [number] = candidates;
  return Number.isSafeInteger(number) ? number : undefined;
}

export function githubClient(repository, token) {
  if (!/^[\w.-]+\/[\w.-]+$/.test(repository ?? "") || !token) {
    throw new Error("GITHUB_REPOSITORY and GH_TOKEN are required");
  }
  const url = "https://api.github.com/repos/" + repository;
  return async (method, path, body, allowed = []) => {
    const response = await fetch(url + path, {
      method,
      headers: {
        Accept: "application/vnd.github+json",
        Authorization: "Bearer " + token,
        "Content-Type": "application/json",
        "X-GitHub-API-Version": "2022-11-28",
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (allowed.includes(response.status)) return null;
    if (!response.ok) throw new Error(method + " " + path + " returned HTTP " + response.status);
    return response.status === 204 ? undefined : response.json();
  };
}

export class Roadmap {
  constructor(manifest, request) {
    this.items = new Map(manifest.items.map(item => [item.id, item]));
    this.request = request;
  }

  async list(path) {
    const rows = [];
    for (let page = 1; ; page++) {
      const separator = path.includes("?") ? "&" : "?";
      const batch = await this.request("GET", path + separator + "per_page=100&page=" + page);
      rows.push(...batch);
      if (batch.length < 100) return rows;
    }
  }

  async issues() {
    const entries = new Map();
    for (const issue of await this.list("/issues?state=all&labels=roadmap")) {
      if (issue.pull_request) continue;
      const id = /^<!-- sxng:item:(ROADMAP|B\d\d(?:\.\d+)?) -->\r?$/m.exec(issue.body ?? "")?.[1];
      if (!this.items.has(id)) continue;
      if (entries.has(id)) throw new Error("Duplicate roadmap issue: " + id);
      entries.set(id, issue);
    }
    return entries;
  }

  async seed() {
    const labels = new Map((await this.list("/labels")).map(label => [label.name, label]));
    for (const [name, color, description] of labelDefinitions(this.items.values())) {
      const existing = labels.get(name);
      if (!existing) {
        await this.request("POST", "/labels", { name, color, description });
      } else if (existing.color !== color || existing.description !== description) {
        await this.request("PATCH", "/labels/" + encodeURIComponent(name), { color, description });
      }
    }
    const issues = await this.issues();
    for (const item of this.items.values()) {
      const existing = issues.get(item.id);
      if (existing) {
        if (item.initiallyDone && existing.state === "open") {
          await this.request("PATCH", "/issues/" + existing.number, { state: "closed", state_reason: "completed" });
        }
        continue;
      }
      const lines = ["<!-- sxng:item:" + item.id + " -->", "", item.summary, "", linksStart, linksEnd];
      if (item.kind === "task") {
        lines.push("", "## Acceptance criteria", "", ...item.acceptance.map(criterion => "- [ ] " + criterion));
        if (!item.initiallyDone) {
          lines.push("", "When a task is ready, comment /claim. Use Closes #n in the final PR and Refs #n in a partial PR.");
        }
      }
      const issue = await this.request("POST", "/issues", {
        title: "[" + item.id + "] " + item.title,
        body: lines.join("\n"),
        labels: ["roadmap", "type: " + item.kind, ...scopeLabels(item)],
      });
      if (item.initiallyDone) {
        await this.request("PATCH", "/issues/" + issue.number, { state: "closed", state_reason: "completed" });
      }
    }
    await this.reconcile();
  }

  blocked(item, issues) {
    return (item.after ?? []).filter(id => !done(issues.get(id)));
  }

  async claim(event, issues, pulls) {
    if (event.issue?.pull_request || event.comment?.user?.type !== "User") return;
    const command = event.comment.body.trim().toLowerCase();
    if (command !== "/claim" && command !== "/unclaim") return;
    const number = event.issue.number;
    const entry = [...issues].find(([, issue]) => issue.number === number);
    if (!entry || this.items.get(entry[0]).kind !== "task") return;
    const [id, issue] = entry;
    const login = event.comment.user.login;
    const route = "/issues/" + number;
    const reply = body => this.request("POST", route + "/comments", { body });
    if (issue.state !== "open") return reply("Task is closed.");

    if (command === "/unclaim") {
      if (!isAssignee(issue, login)) return reply("You can only release your own assignment.");
      if (pulls.some(pull => locateTask(pull.body) === number && pull.user.login.toLowerCase() === login.toLowerCase())) {
        return reply("Close or unlink your open PR before releasing the task.");
      }
      const updated = await this.request("DELETE", route + "/assignees", { assignees: [login] });
      issues.set(id, updated);
      return reply("Task released.");
    }

    if (isAssignee(issue, login)) return;
    if (issue.assignees?.length) return reply("Task is already assigned.");
    const blocked = this.blocked(this.items.get(id), issues);
    if (blocked.length) return reply("Task is blocked by: " + blocked.join(", ") + ".");
    const updated = await this.request("POST", route + "/assignees", { assignees: [login] }, [403, 422]);
    if (!updated || !isAssignee(updated, login)) {
      return reply("GitHub did not allow this assignment. A maintainer can review the contributor's access.");
    }
    issues.set(id, updated);
    await reply("Task assigned to @" + login + ". Link your PR to this issue.");
  }

  async setLabels(record, wanted, managed) {
    const current = (record.labels ?? []).map(label => label.name ?? label);
    const route = "/issues/" + record.number + "/labels";
    const add = wanted.filter(label => !current.includes(label));
    if (add.length) await this.request("POST", route, { labels: add });
    for (const label of current) {
      if (!wanted.includes(label) && managed(label)) {
        await this.request("DELETE", route + "/" + encodeURIComponent(label), undefined, [404]);
      }
    }
  }

  async updateLinks(item, issue, issues) {
    const children = [...this.items.values()].filter(child => child.parent === item.id);
    const lines = [linksStart];
    if (item.parent && issues.has(item.parent)) {
      lines.push("Tracking: #" + issues.get(item.parent).number);
    }
    if (item.after?.length) {
      lines.push("Depends on: " + item.after.map(id => issues.has(id) ? "#" + issues.get(id).number : id).join(", "));
    }
    if (children.length) {
      lines.push("", "## Tasks", "");
      for (const child of children) {
        const linked = issues.get(child.id);
        const marker = done(linked) ? "[x]" : "[ ]";
        lines.push("- " + marker + " " + (linked ? "#" + linked.number : child.id + " " + child.title));
      }
    }
    lines.push(linksEnd);
    const start = issue.body?.indexOf(linksStart) ?? -1;
    const end = issue.body?.indexOf(linksEnd, start) ?? -1;
    if (start < 0 || end < 0) return;
    const body = issue.body.slice(0, start) + lines.join("\n") + issue.body.slice(end + linksEnd.length);
    if (body !== issue.body) await this.request("PATCH", "/issues/" + issue.number, { body });
  }

  async reconcile(eventName = "", event = {}) {
    const issues = await this.issues();
    if (!issues.size) return;
    if (eventName === "issues" && event.action === "opened" &&
        ![...issues.values()].some(issue => issue.number === event.issue.number)) {
      await this.request("POST", "/issues/" + event.issue.number + "/labels", { labels: ["needs: triage"] });
    }
    const [mainPulls, labPulls] = await Promise.all([
      this.list("/pulls?state=open&base=main"),
      this.list("/pulls?state=open&base=lab"),
    ]);
    const pulls = new Map([...mainPulls, ...labPulls].map(pull => [pull.number, pull]));
    if (eventName === "issue_comment") await this.claim(event, issues, [...pulls.values()]);
    await this.updateEpics(issues);

    const tasksByNumber = new Map([...issues].filter(([id]) => this.items.get(id).kind === "task")
      .map(([id, issue]) => [issue.number, { item: this.items.get(id), issue }]));
    const underReview = new Set(mainPulls.filter(pull => {
      const task = tasksByNumber.get(locateTask(pull.body));
      return task && !pull.draft && isAssignee(task.issue, pull.user.login);
    }).map(pull => locateTask(pull.body)));

    const issueManaged = label => /^(?:area|block|status|type): /.test(label);
    for (const [id, issue] of issues) {
      const item = this.items.get(id);
      let status = "ready";
      if (issue.state === "closed") status = done(issue) ? "done" : "closed";
      else if (this.blocked(item, issues).length) status = "blocked";
      else if (underReview.has(issue.number)) status = "review";
      else if (issue.assignees?.length) status = "claimed";
      await this.setLabels(issue, ["roadmap", "type: " + item.kind, ...scopeLabels(item), "status: " + status], issueManaged);
      await this.updateLinks(item, issue, issues);
    }

    const changedPull = eventName === "pull_request_target" ? event.pull_request : undefined;
    if (changedPull && !pulls.has(changedPull.number)) {
      pulls.set(changedPull.number, await this.request("GET", "/pulls/" + changedPull.number));
    }
    if (["workflow_run", "schedule", "workflow_dispatch"].includes(eventName)) {
      const recent = await Promise.all(["main", "lab"].map(base => this.request(
        "GET", "/pulls?state=closed&base=" + base + "&sort=updated&direction=desc&per_page=100",
      )));
      for (const pull of recent.flat()) {
        const label = "status: " + (pull.merged_at || pull.merged ? "done" : "closed");
        if (!(pull.labels ?? []).some(existing => (existing.name ?? existing) === label)) {
          pulls.set(pull.number, pull);
        }
      }
    }
    const pullManaged = label => /^(?:area|block|status): /.test(label) || ["needs: issue", "needs: claim"].includes(label);
    for (const pull of pulls.values()) {
      const task = tasksByNumber.get(locateTask(pull.body));
      const labels = task ? scopeLabels(task.item) : ["needs: issue"];
      if (pull.state === "closed") labels.push("status: " + (pull.merged_at || pull.merged ? "done" : "closed"));
      else {
        if (task && !isAssignee(task.issue, pull.user.login)) labels.push("needs: claim");
        labels.push("status: " + (pull.draft ? "draft" : "review"));
      }
      await this.setLabels(pull, labels, pullManaged);
    }
  }

  async updateEpics(issues) {
    for (const item of this.items.values()) {
      const epic = issues.get(item.id);
      if (item.kind !== "epic" || !epic) continue;
      const children = [...this.items.values()].filter(child => child.parent === item.id);
      const complete = children.length > 0 && children.every(child => done(issues.get(child.id)));
      const shouldClose = complete && epic.state === "open";
      const shouldReopen = !complete && done(epic);
      if (shouldClose || shouldReopen) {
        const patch = shouldClose ? { state: "closed", state_reason: "completed" } : { state: "open" };
        issues.set(item.id, await this.request("PATCH", "/issues/" + epic.number, patch));
      }
    }
  }
}

async function main() {
  const manifest = JSON.parse(await readFile(source, "utf8"));
  validate(manifest);
  const operation = process.argv[2] ?? process.env.ROADMAP_OPERATION;
  if (operation === "validate") return;
  const roadmap = new Roadmap(manifest, githubClient(process.env.GITHUB_REPOSITORY, process.env.GH_TOKEN));
  if (operation === "seed") {
    await roadmap.seed();
  } else {
    const payload = process.env.GITHUB_EVENT_PATH;
    const event = payload ? JSON.parse(await readFile(payload, "utf8")) : {};
    await roadmap.reconcile(process.env.GITHUB_EVENT_NAME, event);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(error => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
