# 11. Replacing and deleting what exists, by the hash of what was read

Date: 2026-12-28

## Status

Accepted. Adds to ADR 2: `preview` of these commands reads from the server and needs a token. ADR 16 replaces point 3 for
pages: only what is lost in a changed part is refused.

## Context

atldc could only add. To change a description, a page or a comment, or to delete one, an agent had to call
the REST API by itself, past the permission grades and past every check of atldc.

Replacing a text can destroy what somebody else wrote. The servers help little against that:

- Jira has no conflict check. It takes any new description or comment. Both have a history at most, and a
  deleted issue or comment cannot be brought back.
- Confluence refuses a page or comment whose version number is not the next one. An inline comment puts a
  marker into the page and does not raise the version, so a replaced body can lose it unseen.
- A deleted page goes to the trash of its space. A deleted comment does not, and its replies move up.
- The images of a text are attachments of its issue or page, and two texts can share one. When a text no longer
  shows an image, or a comment is deleted, the attachment stays.
- Markdown cannot hold everything that a body has. `read` lists it as `simplified`. A body that is read,
  changed and written again no longer has it.

Two shapes were compared on 2026-12-28 by giving claude-haiku-5-5 the help text and one of 14 tasks per
call, six times each:

| Shape | Correct |
|---|---|
| `update-comment <PAGE> <COMMENT>`, `delete-comment <PAGE> <COMMENT>` | 82 of 84 |
| `update <PAGE> --comment <COMMENT>`, `delete <PAGE> --comment <COMMENT>` | 82 of 84 |

All four misses were the right command under `preview` instead of `write`.

## Decision

1. **The new commands are `update`, `update-comment`, `delete` and `delete-comment`**, each for an issue
   and for a page, under `preview` and `write`. `update` replaces the description of an issue or the body of
   a page and nothing else.
2. **`read` prints a hash with every body**, and each of these commands needs it as `--body-hash`. If the body
   on the server has another hash, atldc changes nothing and ends with the exit code 2. The refusal does not
   name the new hash, as the caller has to read the new body.
3. **An update is refused if the body on the server has something that Markdown cannot hold.** The refusal
   lists it. `--allow-loss` replaces the body all the same.
4. **`preview` makes the same checks**, so it reads from the server and needs a token. It shows the text that
   would be sent or deleted.
5. **`write` deletes only on a server with `allow_delete = true`** in the config. `read_only` refuses updates
   and deletions as it does every `write`.
6. **On Confluence the next version number is sent too.** If the server refuses it, somebody was faster, and
   that is a refusal as in point 2.
7. **An update and the deletion of a comment name the images that nothing shows afterwards.** These are attachments
   that the old text showed, that have a name as only atldc gives it (ADR 8), and that no present text of the
   issue or page has in it. They stay.
8. **`delete-unused-images` deletes all such attachments of an issue or page**, also those that were left before.
   It is a deletion as in point 5, and `preview` lists what would go.

## Consequences

- An agent cannot replace or delete a text that it has not read in its present state.
- Jira can still lose a change that somebody makes between the check and the request, which follow each other
  at once.
- The hash covers one body. An issue that gets a comment after it was read can still be deleted, with the
  comment. `preview` says how many comments and attachments go with it.
- A page with a macro that Markdown does not know can be changed with `--allow-loss` only, and loses the macro. (No
  longer, see ADR 16.)
- An image can count as unused although somebody needs it. Jira does not say that there are comments which the
  user may not see. On Confluence, old versions of the page, unpublished drafts and other pages can show an image too,
  and a macro such as a gallery shows it without its name. There the attachment goes to the trash of the space.
- An image that another call of atldc has just attached is unused until its text follows.
- `allow_delete` is a guard against mistakes, as `read_only` is. An agent that can edit the config can set it.

## Alternatives rejected

- **`--comment <COMMENT>` as an option.** It was as easy to get right, but a call that forgets it would delete
  the page instead of the comment.
- **The version number instead of a hash.** Jira has none, and an inline comment does not raise that of a page.
- **Keeping the parts that Markdown cannot hold.** atldc would have to know where they belong in a text that
  may have changed anywhere. (ADR 16 does this for pages, as the hash proves which text was changed.)
- **A warning instead of the refusal in point 3.** It would come after the loss.
- **Deleting the unused images with each update.** Old versions of a page would lose their images unasked.
- **No opt-in for deleting.** The permission rules of an agent match the start of a command line. They cannot
  allow every `write` but the deletions.
