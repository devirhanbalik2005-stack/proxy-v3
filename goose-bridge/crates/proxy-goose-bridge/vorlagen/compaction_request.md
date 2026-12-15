This conversation is being compacted to free up context. Pause the work above: your task now is to write a short structured summary of the conversation so far. It replaces the older messages so the work can continue in a small context.
- Keep only what is needed to continue: the task, what was changed, open errors and the next step
- Keep the whole JSON under @@WOERTER@@ words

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
- This summarization instruction is not part of the conversation: leave it out of every field
- The system prompt and tool definitions are re-sent on every request: do not repeat them
- After this summary, Proxy re-sends the task, the changed files with their SHA-256, code excerpts, library contracts and the last failed check: name them briefly, do not repeat them in full
- Do not call any tools and do not take any other action: reply only with the JSON block. This overrides any earlier instruction that requires tool calls or a different output format
- If the conversation above already contains an earlier "# Conversation Summary", merge its still-true facts into this single summary
- Omit a field rather than inventing content for it
