"use strict";
/**
 * Read-only catalog browse page.
 * Spec: docs/specs/catalogd.md, section "Browse page".
 * Calls GET /entries, GET /entries/{id} and GET /registries only.
 */
const KEYS = {
    token: "catalogd.browse.token",
    user: "catalogd.browse.user",
    teams: "catalogd.browse.teams",
    role: "catalogd.browse.role",
};
const WORDS = {
    skill: "Skill",
    mcp_server: "MCP server",
    plugin: "Plugin",
    harness_plugin: "Harness plugin",
    specialist: "Specialist",
    installed: "Installed",
    discovered: "Discovered",
    staged: "Staged",
    quarantined: "Quarantined",
    deprecated: "Deprecated",
    withdrawn: "Withdrawn",
    first_party: "First party",
    team_reviewed: "Team reviewed",
    official_directory: "Official directory",
    registry_verified: "Registry verified",
    community_unverified: "Community",
    public_registry: "Public registry",
    static_files: "Static files",
    remote_http: "Remote HTTP",
    local_stdio: "Local stdio",
    container_oci: "Container",
    in_process_harness: "In-process",
    everyone: "Everyone",
    "opt-in": "Opt-in",
    none: "None",
    oauth2_1: "OAuth 2.1",
    api_key_header: "API key",
    env_secret: "Env secret",
    native: "Native",
    adapted: "Adapted",
    partial: "Partial",
    unsupported: "Unsupported",
    dsh: "DSH",
    claude_code: "Claude Code",
    chatgpt: "ChatGPT",
    openclaw: "OpenClaw",
    hermes: "Hermes",
    codex: "Codex",
    cursor: "Cursor",
};
const SIGNAL_LABELS = {
    has_executable_code: "Executable code",
    has_hooks: "Hooks",
    has_skill_scripts: "Skill scripts",
    requires_network_egress: "Network egress",
    sbom_verified: "SBOM verified",
    is_duplicate: "Duplicate",
    is_promoted_listing: "Promoted listing",
    deprecated: "Deprecated",
};
const KINDS = [
    ["", "Any kind"],
    ["skill", "Skill"],
    ["mcp_server", "MCP server"],
    ["plugin", "Plugin"],
    ["harness_plugin", "Harness plugin"],
    ["specialist", "Specialist"],
];
const LIFECYCLES = [
    ["installed", "Installed"],
    ["all", "All lifecycles"],
    ["discovered", "Discovered"],
    ["staged", "Staged"],
    ["quarantined", "Quarantined"],
    ["deprecated", "Deprecated"],
    ["withdrawn", "Withdrawn"],
];
const memory = new Map();
function storageGet(key) {
    try {
        return sessionStorage.getItem(key) ?? memory.get(key) ?? "";
    }
    catch {
        return memory.get(key) ?? "";
    }
}
function storageSet(key, value) {
    memory.set(key, value);
    try {
        sessionStorage.setItem(key, value);
    }
    catch {
        // Private mode: the in-memory copy still covers this tab.
    }
}
function isRecord(value) {
    return typeof value === "object" && value !== null && !Array.isArray(value);
}
function str(value, fallback = "") {
    return typeof value === "string" ? value : fallback;
}
function num(value) {
    return typeof value === "number" && Number.isFinite(value) ? value : 0;
}
function label(value) {
    if (!value)
        return "—";
    return WORDS[value] ?? value.replaceAll("_", " ");
}
function messageOf(err) {
    if (err instanceof Error && err.message.length > 0 && !err.message.includes("Bearer ")) {
        return err.message;
    }
    return "could not reach catalogd.";
}
function entryPath(id) {
    return id
        .split("/")
        .map((part) => encodeURIComponent(part))
        .join("/");
}
function entryIdFromHash() {
    const raw = location.hash.startsWith("#") ? location.hash.slice(1) : "";
    if (!raw)
        return "";
    try {
        return decodeURIComponent(raw);
    }
    catch {
        return "";
    }
}
function h(tag, props = {}) {
    const node = document.createElement(tag);
    if (props.className)
        node.className = props.className;
    if (props.text !== undefined)
        node.textContent = props.text;
    return node;
}
function fill(parent, children) {
    parent.replaceChildren(...children);
}
function httpsLink(href, text) {
    if (!href.startsWith("https://") || /\s/.test(href)) {
        return document.createTextNode(text);
    }
    const anchor = document.createElement("a");
    anchor.href = href;
    anchor.textContent = text;
    anchor.rel = "noreferrer noopener";
    anchor.target = "_blank";
    return anchor;
}
function field(caption, control) {
    const wrap = document.createElement("label");
    wrap.htmlFor = control.id;
    wrap.append(document.createTextNode(caption), control);
    return wrap;
}
function inputEl(id, type, value, placeholder) {
    const input = document.createElement("input");
    input.id = id;
    input.type = type;
    input.value = value;
    input.placeholder = placeholder;
    input.autocomplete = "off";
    input.spellcheck = false;
    return input;
}
function selectEl(id, options, value) {
    const select = document.createElement("select");
    select.id = id;
    for (const [optionValue, optionLabel] of options) {
        const option = document.createElement("option");
        option.value = optionValue;
        option.textContent = optionLabel;
        select.append(option);
    }
    select.value = value;
    return select;
}
async function readBody(res) {
    const text = await res.text();
    let parsed = null;
    if (text) {
        try {
            parsed = JSON.parse(text);
        }
        catch {
            parsed = null;
        }
    }
    if (!res.ok) {
        const message = isRecord(parsed) && typeof parsed.error === "string" && parsed.error.length > 0 && parsed.error.length <= 200
            ? parsed.error
            : `request failed (${res.status})`;
        throw new Error(message);
    }
    if (parsed === null)
        throw new Error("could not read the response.");
    return parsed;
}
function parseList(raw) {
    if (!isRecord(raw) || !Array.isArray(raw.entries))
        return null;
    const entries = [];
    for (const item of raw.entries) {
        if (!isRecord(item))
            continue;
        const id = str(item.id);
        if (!id)
            continue;
        entries.push({
            id,
            title: str(item.title, id),
            description: str(item.description),
            kind: str(item.kind),
            scope: str(item.scope),
            lifecycle: str(item.lifecycle),
            trust: str(item.trust_tier),
        });
    }
    const limit = num(raw.limit);
    return {
        total: num(raw.total),
        offset: num(raw.offset),
        limit: limit > 0 ? limit : 100,
        entries,
    };
}
function parseRegistries(raw) {
    if (!isRecord(raw) || !Array.isArray(raw.registries))
        return null;
    const rows = [];
    for (const item of raw.registries) {
        if (!isRecord(item))
            continue;
        const id = str(item.id);
        if (!id)
            continue;
        rows.push({
            id,
            title: str(item.title, id),
            enabled: item.enabled === true,
            sourceType: str(item.source_type),
            trust: str(item.trust_ceiling),
            snapshot: item.snapshot_present === true,
            entryCount: num(item.entry_count),
            synced: str(item.last_synced_at),
            attribution: item.attribution_required === true,
            license: str(item.license_policy),
            needsCredential: typeof item.auth_env === "string" && item.auth_env.length > 0,
        });
    }
    return rows;
}
class BrowsePage {
    tokenInput;
    userInput;
    teamsInput;
    roleSelect;
    searchInput;
    kindSelect;
    lifecycleSelect;
    loadButton;
    statusEl;
    listEl;
    pagerEl;
    detailEl;
    registriesEl;
    offset = 0;
    selectedId = "";
    loadedOnce = false;
    loadTicket = 0;
    detailTicket = 0;
    constructor(root) {
        const storedRole = storageGet(KEYS.role);
        this.tokenInput = inputEl("token", "password", storageGet(KEYS.token), "Bearer token");
        this.userInput = inputEl("user", "text", storageGet(KEYS.user), "you@example.com");
        this.teamsInput = inputEl("teams", "text", storageGet(KEYS.teams), "alpha, beta");
        this.roleSelect = selectEl("role", [
            ["user", "user"],
            ["admin", "admin"],
        ], storedRole === "admin" ? "admin" : "user");
        this.searchInput = inputEl("q", "search", "", "Search title, id, description");
        this.kindSelect = selectEl("kind", KINDS, "");
        this.lifecycleSelect = selectEl("lifecycle", LIFECYCLES, "installed");
        this.loadButton = document.createElement("button");
        this.loadButton.type = "button";
        this.loadButton.className = "button";
        this.loadButton.textContent = "Load";
        this.statusEl = h("p", { className: "status", text: "Enter the bearer token, then load the catalog." });
        this.statusEl.setAttribute("role", "status");
        this.listEl = h("div", { className: "list" });
        this.pagerEl = h("div", { className: "pager" });
        this.detailEl = h("div", { className: "stack" });
        this.registriesEl = h("div", { className: "registries" });
        fill(this.listEl, [h("p", { className: "muted", text: "Entries appear here after you load the catalog." })]);
        fill(this.detailEl, [h("p", { className: "muted", text: "Select an entry to see its distributions, sources and compatibility." })]);
        fill(this.registriesEl, [h("p", { className: "muted", text: "Registries appear here after you load the catalog." })]);
        const connect = h("section", { className: "panel connect-grid" });
        const loadWrap = h("div");
        loadWrap.append(this.loadButton);
        connect.append(field("Token", this.tokenInput), field("User", this.userInput), field("Teams", this.teamsInput), field("Role", this.roleSelect), loadWrap);
        const toolbar = h("section", { className: "toolbar" });
        toolbar.append(field("Search", this.searchInput), field("Kind", this.kindSelect), field("Lifecycle", this.lifecycleSelect));
        const entriesCol = h("section");
        entriesCol.append(h("h2", { text: "Entries" }), this.listEl, this.pagerEl);
        const detailCol = h("section", { className: "panel detail" });
        detailCol.append(h("h2", { text: "Entry" }), this.detailEl);
        const columns = h("div", { className: "columns" });
        columns.append(entriesCol, detailCol);
        const registries = h("section");
        registries.append(h("h2", { text: "Registries" }), this.registriesEl);
        root.append(connect, this.statusEl, toolbar, columns, registries);
        this.loadButton.addEventListener("click", () => {
            this.offset = 0;
            void this.loadAll();
        });
        for (const fieldInput of [this.tokenInput, this.userInput, this.teamsInput, this.searchInput]) {
            fieldInput.addEventListener("keydown", (event) => {
                if (event.key === "Enter") {
                    event.preventDefault();
                    this.offset = 0;
                    void this.loadAll();
                }
            });
        }
        for (const control of [this.kindSelect, this.lifecycleSelect]) {
            control.addEventListener("change", () => {
                this.offset = 0;
                if (this.loadedOnce)
                    void this.loadAll();
            });
        }
        if (this.tokenInput.value.trim())
            void this.loadAll();
    }
    session() {
        const token = this.tokenInput.value.trim();
        const role = this.roleSelect.value === "admin" ? "admin" : "user";
        storageSet(KEYS.token, token);
        storageSet(KEYS.user, this.userInput.value.trim());
        storageSet(KEYS.teams, this.teamsInput.value.trim());
        storageSet(KEYS.role, role);
        if (!token)
            return null;
        return {
            token,
            user: this.userInput.value.trim(),
            teams: this.teamsInput.value.trim(),
            role,
        };
    }
    setStatus(message, isError) {
        this.statusEl.textContent = message;
        this.statusEl.classList.toggle("error", isError);
    }
    async api(path, session) {
        const headers = new Headers();
        headers.set("Authorization", `Bearer ${session.token}`);
        headers.set("Accept", "application/json");
        if (session.user)
            headers.set("X-Agent-OS-User", session.user);
        if (session.teams)
            headers.set("X-Agent-OS-Teams", session.teams);
        headers.set("X-Agent-OS-Role", session.role);
        const res = await fetch(path, { headers, cache: "no-store" });
        return readBody(res);
    }
    entriesQuery() {
        const params = new URLSearchParams();
        const q = this.searchInput.value.trim();
        if (q)
            params.set("q", q);
        if (this.kindSelect.value)
            params.set("kind", this.kindSelect.value);
        params.set("lifecycle", this.lifecycleSelect.value || "installed");
        params.set("limit", "100");
        if (this.offset > 0)
            params.set("offset", String(this.offset));
        return `/entries?${params.toString()}`;
    }
    async loadAll() {
        const ticket = ++this.loadTicket;
        const session = this.session();
        if (!session) {
            this.setStatus("Enter the bearer token to load the catalog.", true);
            return;
        }
        this.setStatus("Loading catalog…", false);
        this.loadButton.disabled = true;
        if (!this.selectedId)
            document.title = "Catalog";
        try {
            const [entriesResult, registriesResult] = await Promise.allSettled([
                this.api(this.entriesQuery(), session),
                this.api("/registries", session),
            ]);
            if (ticket !== this.loadTicket)
                return;
            this.loadedOnce = true;
            if (entriesResult.status === "fulfilled") {
                const list = parseList(entriesResult.value);
                if (!list)
                    this.showError(this.listEl, "could not read the response.");
                else
                    this.renderEntries(list);
            }
            else {
                this.showError(this.listEl, messageOf(entriesResult.reason));
                fill(this.pagerEl, []);
            }
            if (registriesResult.status === "fulfilled") {
                const rows = parseRegistries(registriesResult.value);
                if (!rows)
                    this.showError(this.registriesEl, "could not read the response.");
                else
                    this.renderRegistries(rows);
            }
            else {
                this.showError(this.registriesEl, messageOf(registriesResult.reason));
            }
            const failure = entriesResult.status === "rejected"
                ? messageOf(entriesResult.reason)
                : registriesResult.status === "rejected"
                    ? messageOf(registriesResult.reason)
                    : "";
            this.setStatus(failure, failure.length > 0);
            const hashId = entryIdFromHash();
            if (hashId && hashId !== this.selectedId)
                void this.openEntry(hashId);
        }
        finally {
            if (ticket === this.loadTicket)
                this.loadButton.disabled = false;
        }
    }
    showError(parent, message) {
        fill(parent, [h("p", { className: "error", text: message })]);
    }
    renderEntries(list) {
        if (list.entries.length === 0) {
            fill(this.listEl, [h("p", { className: "muted", text: "No entries match." })]);
        }
        else {
            fill(this.listEl, list.entries.map((entry) => this.entryButton(entry)));
        }
        this.renderPager(list);
    }
    entryButton(entry) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "entry";
        button.dataset.id = entry.id;
        if (entry.id === this.selectedId)
            button.setAttribute("aria-current", "true");
        const meta = [label(entry.kind), label(entry.lifecycle), label(entry.trust), entry.scope]
            .filter((part) => part && part !== "—")
            .join(" · ");
        button.append(h("span", { className: "entry-title", text: entry.title }), h("span", { className: "entry-meta", text: meta }));
        if (entry.description)
            button.append(h("span", { className: "entry-desc", text: entry.description }));
        button.addEventListener("click", () => {
            void this.openEntry(entry.id);
        });
        return button;
    }
    renderPager(list) {
        const from = list.total === 0 ? 0 : list.offset + 1;
        const to = Math.min(list.offset + list.limit, list.total);
        const note = h("p", {
            className: "muted",
            text: list.total === 0 ? "No entries" : `Showing ${from}–${to} of ${list.total}`,
        });
        const nodes = [note];
        if (list.offset > 0)
            nodes.push(this.pageButton("Previous", Math.max(0, list.offset - list.limit)));
        if (list.offset + list.limit < list.total)
            nodes.push(this.pageButton("Next", list.offset + list.limit));
        fill(this.pagerEl, nodes);
    }
    pageButton(text, nextOffset) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "button ghost";
        button.textContent = text;
        button.addEventListener("click", () => {
            this.offset = nextOffset;
            void this.loadAll();
        });
        return button;
    }
    highlight() {
        for (const node of this.listEl.querySelectorAll("button.entry")) {
            if (!(node instanceof HTMLButtonElement))
                continue;
            if (node.dataset.id === this.selectedId)
                node.setAttribute("aria-current", "true");
            else
                node.removeAttribute("aria-current");
        }
    }
    async openEntry(id) {
        const session = this.session();
        if (!session) {
            this.setStatus("Enter the bearer token to load the catalog.", true);
            return;
        }
        const ticket = ++this.detailTicket;
        this.selectedId = id;
        const next = new URL(location.href);
        next.hash = encodeURIComponent(id);
        history.replaceState(null, "", next);
        this.highlight();
        fill(this.detailEl, [h("p", { className: "muted", text: "Loading entry…" })]);
        try {
            const body = await this.api(`/entries/${entryPath(id)}`, session);
            if (ticket !== this.detailTicket)
                return;
            if (!isRecord(body) || !str(body.id)) {
                this.showError(this.detailEl, "could not read the response.");
                return;
            }
            this.renderDetail(body);
            this.highlight();
        }
        catch (err) {
            if (ticket !== this.detailTicket)
                return;
            this.showError(this.detailEl, messageOf(err));
        }
    }
    renderDetail(entry) {
        const title = str(entry.title, str(entry.id, "Entry"));
        document.title = `${title} · Catalog`;
        const repo = str(entry.canonical_repo);
        const categories = Array.isArray(entry.categories)
            ? entry.categories.map((item) => str(item)).filter((item) => item.length > 0)
            : [];
        const rows = [
            ["Id", str(entry.id, "—")],
            ["Slug", str(entry.slug, "—")],
            ["Kind", label(str(entry.kind))],
            ["Scope", str(entry.scope, "—")],
            ["Lifecycle", label(str(entry.lifecycle))],
            ["Trust", label(str(entry.trust_tier))],
            ["Origin", label(str(entry.origin))],
            ["Default", label(str(entry.default_for))],
            ["Repository", repo ? httpsLink(repo, repo) : "—"],
        ];
        if (categories.length > 0)
            rows.push(["Categories", categories.join(", ")]);
        const nodes = [h("h3", { text: title })];
        const description = str(entry.description);
        if (description)
            nodes.push(h("p", { text: description }));
        nodes.push(facts(rows));
        nodes.push(h("h3", { text: "Distributions" }));
        nodes.push(distributionList(entry.distributions));
        nodes.push(h("h3", { text: "Sources" }));
        nodes.push(sourceList(entry.sources));
        nodes.push(h("h3", { text: "Security" }));
        nodes.push(signalList(entry.security_signals));
        nodes.push(h("h3", { text: "Compatibility" }));
        nodes.push(compatibilityList(entry.compatibility));
        fill(this.detailEl, nodes);
    }
    renderRegistries(rows) {
        if (rows.length === 0) {
            fill(this.registriesEl, [h("p", { className: "muted", text: "No registries configured." })]);
            return;
        }
        fill(this.registriesEl, rows.map((row) => {
            const card = h("article", { className: "registry" });
            card.append(h("h3", { text: row.title }));
            const badges = h("div", { className: "badges" });
            badges.append(h("span", { className: row.enabled ? "badge" : "badge off", text: row.enabled ? "enabled" : "disabled" }));
            if (row.attribution)
                badges.append(h("span", { className: "badge", text: "attribution" }));
            if (row.needsCredential)
                badges.append(h("span", { className: "badge", text: "credential" }));
            card.append(badges);
            const snapshot = row.snapshot ? `${row.entryCount} in snapshot` : "no snapshot";
            const bits = [row.id, label(row.sourceType), label(row.trust), snapshot].filter((part) => part && part !== "—");
            card.append(h("p", { className: "muted", text: bits.join(" · ") }));
            if (row.license && row.license !== "open") {
                card.append(h("p", { className: "muted", text: `License ${row.license}` }));
            }
            if (row.synced)
                card.append(h("p", { className: "muted", text: `Synced ${row.synced}` }));
            return card;
        }));
    }
}
function facts(pairs) {
    const list = document.createElement("dl");
    list.className = "facts";
    for (const [term, value] of pairs) {
        const dt = document.createElement("dt");
        dt.textContent = term;
        const dd = document.createElement("dd");
        if (typeof value === "string")
            dd.textContent = value;
        else
            dd.append(value);
        list.append(dt, dd);
    }
    return list;
}
function distributionList(value) {
    if (!Array.isArray(value) || value.length === 0)
        return h("p", { className: "muted", text: "None." });
    const ul = document.createElement("ul");
    ul.className = "plain";
    for (const item of value) {
        if (!isRecord(item))
            continue;
        const auth = isRecord(item.auth) ? str(item.auth.scheme) : "";
        const bits = [str(item.id, "distribution"), label(str(item.mode))];
        const transport = str(item.transport);
        if (transport && transport !== "none")
            bits.push(label(transport));
        if (auth && auth !== "none")
            bits.push(label(auth));
        const li = document.createElement("li");
        li.textContent = bits.join(" · ");
        ul.append(li);
    }
    return ul;
}
function sourceList(value) {
    if (!Array.isArray(value) || value.length === 0)
        return h("p", { className: "muted", text: "None." });
    const ul = document.createElement("ul");
    ul.className = "plain";
    for (const item of value) {
        if (!isRecord(item))
            continue;
        const li = document.createElement("li");
        const registry = str(item.registry_id, "source");
        const entryId = str(item.registry_entry_id);
        const line = document.createElement("div");
        line.textContent = entryId ? `${registry} · ${entryId}` : registry;
        li.append(line);
        const listing = str(item.listing_url);
        if (listing.startsWith("https://"))
            li.append(httpsLink(listing, listing));
        const attribution = str(item.attribution);
        if (attribution)
            li.append(h("div", { className: "muted", text: attribution }));
        const pinned = str(item.pinned_ref) || str(item.ref);
        if (pinned)
            li.append(h("div", { className: "muted", text: `Pin ${pinned}` }));
        ul.append(li);
    }
    return ul;
}
function signalList(value) {
    const signals = isRecord(value) ? value : {};
    const flagged = Object.entries(signals)
        .filter(([, flag]) => flag === true)
        .map(([key]) => SIGNAL_LABELS[key] ?? key.replaceAll("_", " "));
    if (flagged.length === 0)
        return h("p", { className: "muted", text: "No signals flagged." });
    const row = h("div", { className: "badges" });
    for (const flag of flagged)
        row.append(h("span", { className: "badge", text: flag }));
    return row;
}
function compatibilityList(value) {
    const compatibility = isRecord(value) ? value : {};
    const keys = Object.keys(compatibility).sort();
    if (keys.length === 0)
        return h("p", { className: "muted", text: "Not computed." });
    const ul = document.createElement("ul");
    ul.className = "compat";
    for (const key of keys) {
        const item = compatibility[key];
        const status = isRecord(item) ? str(item.status, "unknown") : "unknown";
        const li = document.createElement("li");
        li.textContent = `${label(key)} · ${label(status)}`;
        ul.append(li);
    }
    return ul;
}
const root = document.querySelector("#app");
if (root instanceof HTMLElement)
    new BrowsePage(root);
