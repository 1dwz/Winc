## Inline AI edit and running an AI session (pi) in the built-in terminal.

## Prompt bar of the inline AI edit

ai-inline-prompt-title = AI Edit
ai-inline-prompt-placeholder = Describe the change…
ai-inline-prompt-hint = Enter to send · Esc to cancel

## Status bar and notices

ai-inline-no-document = The active tab has no editable text
ai-inline-readonly = Couldn’t edit with AI: { $reason }
ai-inline-large = Couldn’t edit with AI: the file is too large
ai-inline-unset = Enter a model on the AI page of Settings first
ai-inline-need-instruction = Describe the change before sending
ai-inline-requesting = AI is generating… (press Ctrl+I again to cancel)
ai-inline-cancelled = Cancelled the AI request
ai-inline-failed = Couldn’t generate the edit: { $error }
ai-inline-bad-reply = The model’s reply could not be used: { $reason }
ai-inline-empty-edits = The model proposed no edits
ai-inline-empty-reply = The model returned no content
ai-inline-busy = Another AI proposal is waiting for confirmation in Winc; handle it first
ai-inline-not-open = The file to edit is not open in Winc
ai-inline-no-change = The model’s edits do not change the text
ai-inline-changed = The document changed while waiting; the AI edit was discarded
ai-inline-review = AI suggestion: Enter to accept · Esc to reject
ai-inline-applied = Applied the AI edit ({ $count } edits)
ai-inline-rejected = Rejected the AI suggestion
ai-inline-superseded = Replaced by a new AI request
ai-inline-document-closed = The document to edit was closed

## Why an edit could not be located or applied

ai-inline-error-format = the reply is not the requested JSON
ai-inline-error-missing = edit { $n } lacks find or replace
ai-inline-error-empty-find = edit { $n } has an empty find
ai-inline-error-not-found = edit { $n }: the original text was not found in the file (the text the model quoted does not match)
ai-inline-error-ambiguous = edit { $n }: the original text occurs { $count } times in the file
ai-inline-error-overlap = the proposed edits overlap

## Diff tab

ai-inline-diff-title = AI Edit: { $name }
ai-inline-side-before = Current
ai-inline-side-after = AI Suggestion

## Running pi in the built-in terminal

ai-terminal-title = AI (pi)
