"use strict";

// The diagram is illustrative. It never submits inventory or sends alerts.
(() => {
    const figure = document.querySelector(".topology");
    if (!figure) return;

    const play = figure.querySelector("[data-demo-play]");
    const caption = figure.querySelector("[data-demo-caption]");
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    // Start once on view, including when the diagram sits below the fold.
    // A manual walkthrough always takes precedence over the introduction.
    if (!motion.matches && "IntersectionObserver" in window) {
        const observer = new IntersectionObserver(([entry]) => {
            if (entry.intersectionRatio < 0.35) return;
            observer.disconnect();
            if (!motion.matches && !figure.dataset.stage) figure.classList.add("trace-intro");
        }, { threshold: 0.35 });
        observer.observe(figure);
    }
    const stages = [
        ["package", "An npm package and its version enter your stack."],
        ["check", "StackWatch checks the version against OSV.dev."],
        ["finding", "A matching advisory creates a finding."],
        ["alert", "Example match. OSV.dev flags the npm version. Email alerts are optional."],
    ];
    let timer;
    function show(index) {
        const [stage, message] = stages[index];
        figure.dataset.stage = stage;
        caption.textContent = message;
        if (index === stages.length - 1) {
            play.textContent = "Replay example";
            play.removeAttribute("aria-disabled");
        } else {
            timer = window.setTimeout(() => show(index + 1), 600);
        }
    }
    play.hidden = false;
    play.addEventListener("click", () => {
        if (play.hasAttribute("aria-disabled")) return;
        figure.classList.remove("trace-intro");
        play.setAttribute("aria-disabled", "true");
        show(motion.matches ? stages.length - 1 : 0);
    });
    motion.addEventListener("change", () => {
        if (motion.matches) figure.classList.remove("trace-intro");
        if (motion.matches && play.hasAttribute("aria-disabled")) {
            window.clearTimeout(timer);
            show(stages.length - 1);
        }
    });
})();

// Workflow enhancements use the current page only and leave ordinary form submissions intact.
(() => {
  "use strict";
  const byId = id => document.getElementById(id);
  const preview = byId("delivery-preview");
  if (preview) {
    const delivery = byId("delivery");
    const lead = byId("lead-time");
    const form = delivery.form;
    const options = Array.from(form.querySelectorAll('input[type="checkbox"]'));
    const update = () => {
      const selected = options.filter(input => input.checked);
      const dirty = options.some(input => input.checked !== input.defaultChecked) ||
        lead.value !== lead.defaultValue || !delivery.selectedOptions[0].defaultSelected;
      preview.querySelector("span").textContent = dirty ? "· Unsaved changes" : "";
      const lines = selected.length
        ? [delivery.selectedOptions[0].text, "", ...selected.map(input => "• " + input.labels[0].textContent.trim())]
        : ["No finding types selected."];
      if (form.elements.eol.checked) {
        lines.push("", lead.validity.valid
          ? "End-of-life warning window · " + lead.value + (lead.valueAsNumber === 1 ? " day" : " days")
          : "Choose a whole number from 0 to 365 days.");
      }
      preview.querySelector(".email-body").textContent = lines.join("\n");
      preview.hidden = false;
    };
    form.addEventListener("input", update);
    window.addEventListener("pageshow", update);
    update();
  }

  const team = byId("stack-team");
  if (team && team.options.length) {
    const destination = byId("stack-destination");
    const update = () => {
      destination.textContent = "Saving to · " + team.selectedOptions[0].text;
      destination.hidden = false;
    };
    team.addEventListener("change", update);
    update();
  }

  const inventory = byId("inventory-filter");
  if (inventory) {
    const query = byId("inventory-query");
    const rows = Array.from(document.querySelectorAll('tr[id^="item-"]'));
    const update = () => {
      const value = query.value.trim().toLowerCase();
      let visible = 0;
      for (const row of rows) {
        row.hidden = ![row.cells[0], row.cells[1]].some(cell => cell.textContent.toLowerCase().includes(value));
        if (!row.hidden) visible++;
      }
      inventory.querySelector("[role=status]").textContent = visible + " of " + rows.length + " versions";
    };
    query.addEventListener("input", update);
    inventory.hidden = false;
    update();
  }

  const changes = byId("import-changes");
  if (changes) {
    const group = document.createElement("div");
    group.className = "actions flow-filters";
    group.setAttribute("role", "group");
    group.setAttribute("aria-label", "Filter changes for review only");
    const cells = Array.from(changes.querySelectorAll("[data-change]"));
    const counts = new Map([["All", cells.length]]);
    for (const cell of cells) {
      const action = cell.dataset.change;
      counts.set(action, (counts.get(action) || 0) + 1);
    }
    for (const [action, count] of counts) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "button";
      button.setAttribute("aria-pressed", String(action === "All"));
      button.textContent = action + " · " + count;
      button.addEventListener("click", () => {
        for (const item of group.children) item.setAttribute("aria-pressed", String(button === item));
        for (const cell of cells) cell.parentElement.hidden = action !== "All" && action !== cell.dataset.change;
      });
      group.append(button);
    }
    const note = document.createElement("p");
    note.className = "hint";
    note.textContent = "Filters only change this view. Apply import saves all changes.";
    changes.parentElement.before(group, note);
  }

  for (const button of document.querySelectorAll("[data-copy]")) {
    if (!navigator.clipboard?.writeText) continue;
    button.parentElement.hidden = false;
    button.addEventListener("click", async () => {
      const source = byId(button.dataset.copy);
      const status = button.nextElementSibling;
      try {
        await navigator.clipboard.writeText(source.value ?? source.textContent);
        status.textContent = "Copied to clipboard.";
      } catch {
        status.textContent = "Select the value and copy it manually.";
      }
    });
  }

  for (const form of document.querySelectorAll("form[data-role-change], form[data-move]")) {
    form.addEventListener("submit", event => {
      const select = form.querySelector("select");
      const choice = select.selectedOptions[0].text;
      const question = form.hasAttribute("data-move")
        ? "Move “" + choice + "” into “" + form.dataset.move + "”?"
        : form.parentElement.firstElementChild.textContent + " · " + choice + " — confirm this change?";
      if (!window.confirm(question)) event.preventDefault();
    });
  }

  const patch = document.querySelector("#proposal-patch code");
  if (patch) {
    const fragment = document.createDocumentFragment();
    for (const line of patch.textContent.split(/(?<=\n)/)) {
      if (/^[+-]/.test(line)) {
        const mark = document.createElement("span");
        mark.className = line[0] === "+" ? "patch-add" : "patch-remove";
        mark.textContent = line;
        fragment.append(mark);
      } else {
        fragment.append(line);
      }
    }
    patch.replaceChildren(fragment);
  }
})();

// Filter only the server-authorized results. Fragments keep navigation state
// local to this tab without persisting stack identifiers in storage.
(() => {
  const filters = document.querySelector("#finding-filters");
  const back = document.querySelector("[data-return-findings]");
  const params = new URLSearchParams(location.hash.slice(1));
  if (back && params.has("state")) back.hash = params.toString();
  if (!filters) return;

  const table = document.querySelector("#finding-results");
  const rows = Array.from(table.querySelectorAll("tbody tr"));
  const buttons = Array.from(filters.querySelectorAll("[data-filter]"));
  const stack = filters.querySelector("select");
  const reset = filters.querySelector("[data-reset]");
  const names = new Map(rows.map(row => [row.dataset.stack, row.cells[3].textContent]));
  for (const [id, name] of names) stack.add(new Option(name, id));

  const requested = params.get("state");
  let state = buttons.some(b => b.dataset.filter === requested) ? requested : "all";
  stack.value = names.has(params.get("stack")) ? params.get("stack") : "";

  function update() {
    const active = state !== "all" || stack.value !== "";
    const selection = new URLSearchParams({ state });
    if (stack.value) selection.set("stack", stack.value);
    const hash = active ? "#" + selection.toString() : "";
    const counts = { all: 0, open: 0, acknowledged: 0 };
    for (const row of rows) {
      const match = !stack.value || stack.value === row.dataset.stack;
      if (match) {
        counts.all++;
        counts[row.dataset.state]++;
      }
      row.hidden = !match || (state !== "all" && state !== row.dataset.state);
      row.querySelector("th a").hash = hash;
    }
    for (const button of buttons) {
      const key = button.dataset.filter;
      button.setAttribute("aria-pressed", String(key === state));
      button.querySelector("span").textContent = counts[key];
    }
    table.hidden = counts[state] === 0;
    filters.querySelector("[role=status]").textContent = table.hidden
      ? "No matches for these filters."
      : `Showing ${counts[state]} of ${rows.length} findings.`;
    reset.hidden = !active;
    history.replaceState(history.state, "", location.pathname + location.search + hash);
  }

  for (const button of buttons) {
    button.addEventListener("click", () => {
      state = button.dataset.filter;
      update();
    });
  }
  stack.addEventListener("change", update);
  reset.addEventListener("click", () => {
    state = "all";
    stack.value = "";
    update();
    buttons[0].focus();
  });
  update();
  filters.hidden = false;
})();
