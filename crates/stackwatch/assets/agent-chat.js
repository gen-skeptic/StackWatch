"use strict";

const form = document.getElementById("agent-message");
const output = document.getElementById("agent-response");
const status = document.getElementById("agent-status");
const proposals = document.getElementById("agent-saved");
if (form && output && status && proposals) {
    form.addEventListener("submit", async (event) => {
        event.preventDefault();
        const submit = form.querySelector("button[type=submit]");
        submit.disabled = true;
        output.textContent = "";
        proposals.replaceChildren();
        status.textContent = "Waiting for the agent.";
        try {
            const body = new URLSearchParams(new FormData(form));
            const response = await fetch(form.action, {
                method: "POST",
                body,
                credentials: "same-origin",
                headers: { Accept: "text/event-stream" },
            });
            if (!response.ok || !response.body) {
                status.textContent = response.status === 429
                    ? "The agent has reached its daily budget."
                    : "The agent request could not start.";
                return;
            }
            const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
            let buffered = "";
            for (;;) {
                const { value, done } = await reader.read();
                if (done) break;
                buffered += value;
                const events = buffered.split("\n\n");
                buffered = events.pop();
                for (const part of events) {
                    let type = "";
                    const data = [];
                    for (const line of part.split("\n")) {
                        if (line.startsWith("event:")) type = line.slice(6).trim();
                        if (line.startsWith("data:")) data.push(line.slice(5).replace(/^ /, ""));
                    }
                    const text = data.join("\n");
                    if (type === "delta") output.textContent += text;
                    if (type === "status") status.textContent = text;
                    if (type === "proposal" && /^[0-9a-f-]{36}$/.test(text)) {
                        const link = document.createElement("a");
                        link.href = "/agents/proposals/" + text;
                        link.textContent = "Review saved proposal";
                        const item = document.createElement("li");
                        item.append(link);
                        proposals.append(item);
                    }
                }
                if (buffered.length > 512 * 1024) throw new Error("Invalid response");
            }
        } catch {
            status.textContent = "The agent response was interrupted.";
        } finally {
            submit.disabled = false;
        }
    });
}
