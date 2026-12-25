{# Proxy (AP 4.H, IK-1b; AP 4.K-e, E-V3): kürzere Fassung der Goose-Vorlage compaction.md (Goose
   9cb35ed, Apache-2.0). Die Bridge legt sie vor jedem Zug ab und setzt @@WOERTER@@ aus dem
   Kontext. #}
## Task Context
- The context limit was reached in a working session with an agent (you)
- Write a short structured summary of the conversation below so the work can continue in a small context
- Keep only what is needed to continue: the task, what was found and changed, what failed, open errors and the next step
- Keep the whole JSON under @@WOERTER@@ words

**Conversation History:**
{{ messages }}

Output exactly one ```json code block and nothing else, matching this schema:

```json
{
  "user_intent": ["the task and every user request, most important first"],
  "technical_concepts": ["facts found in the code that the next steps need, each as path:line - fact"],
  "files": [
    {
      "path": "path of a file that was edited or is needed next",
      "summary": "what was done to it and why, in one or two sentences",
      "key_code": "at most five lines of this file, copied exactly, that the next edit needs, otherwise omit"
    }
  ],
  "errors_and_fixes": ["open or recent errors, up to three lines of the message quoted verbatim, and their fixes"],
  "problem_solving": ["attempts that failed and why, so that they are not repeated"],
  "pending_tasks": ["unresolved requests, most important first"],
  "current_work": "what was being done when the summary was requested",
  "next_step": "include only if it directly continues the task, otherwise omit"
}
```

Rules for the JSON:
- The JSON is the only thing kept: it must be self-contained, but short
- Every list entry must be a plain string, except `files`, whose entries are objects shaped as shown above
- Apart from `key_code` and quoted error messages, do not copy file contents or tool output: name the file and the symbol instead
- Give a line number only if it was shown in the conversation
- Use only the fields shown above
- `<turn-context>` blocks are ephemeral per-request state: leave them out of every field
- Omit a field rather than inventing content for it
