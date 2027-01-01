# Project TODO and session plan

**Project TODO** in the left navigation (also in a project's menu) opens the project's root `TODO.md` in the
right drawer. The backlog uses ordinary Markdown checkboxes, with heading groups, nesting, a filter and the
option to reveal completed items. Only pending items can be selected.

Select one or more tasks (up to 30) and choose **Prepare session**. The app verifies that the file has not changed,
constructs a concise prompt with the exact selected checklist entries and their file line references, and opens a
new conversation in that project. The prior session's draft is preserved. The new prompt is an editable draft:
choose the model and reasoning effort, then send it when ready. Selection, draft generation and creation do not
launch any model or modify the project's files. The prompt asks the implementing agent to mark only verified
selected entries complete, leaving all other checklist entries untouched. It is editable before submission.

The **Session Tasks** drawer is different: it shows the agent's own execution plan for that conversation. Agent
history automatically contains completed, idle, failed and interrupted delegates, collapsed by default.
Running, starting, needing-feedback and blocked agents remain visible. Expand the history to open previous
sessions and inspect their results. A resumed worker returns to the active list. Nothing is deleted or cancelled
merely because it is shown in history.

The backlog reader is scoped to sidebar projects; it accepts regular UTF-8 `TODO.md` files in the project root
only, rejects symlinks and hardlinks, limits file size, and ignores fenced Markdown examples. The prompt builder
validates the file revision and selected line numbers locally. A stale selection must be refreshed.
