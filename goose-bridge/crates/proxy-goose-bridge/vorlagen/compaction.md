{# Proxy (AP 4.H, IK-1b): kürzere Fassung der Goose-Vorlage compaction.md (Goose 9cb35ed,
   Apache-2.0). Die Bridge legt sie vor jedem Zug ab und setzt @@WOERTER@@ aus dem Kontext. #}
## Task Context
- The context limit was reached in a working session with an agent (you)
- Write a short structured summary of the conversation below so the work can continue in a small context
- Keep only what is needed to continue: the task, what was changed, open errors and the next step
- Keep the whole JSON under @@WOERTER@@ words

**Conversation History:**
{{ messages }}

Output exactly one ```json code block and nothing else, matching this schema:

```json
{
  "user_intent": ["the task and every user request, most important first"],
  "files": [
    {
      "path": "path of a file that was edited or is needed next",
      "summary": "what was done to it and why, in one or two sentences"
    }
  ],
  "errors_and_fixes": ["open or recent errors with the first line of the message quoted verbatim, and their fixes"],
  "pending_tasks": ["unresolved requests, most important first"],
  "current_work": "what was being done when the summary was requested",
  "next_step": "include only if it directly continues the task, otherwise omit"
}
```

Rules for the JSON:
- The JSON is the only thing kept: it must be self-contained, but short
- Every list entry must be a plain string, except `files`, whose entries are objects shaped as shown above
- Do not copy file contents, tool output or long code: name the file and the symbol instead
- `<turn-context>` blocks are ephemeral per-request state: leave them out of every field
- Omit a field rather than inventing content for it
