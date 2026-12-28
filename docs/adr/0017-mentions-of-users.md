# 17. `[~kim]` mentions a user

Date: 2026-12-28

## Status

Accepted. Adds to ADR 5, ADR 7 and ADR 16, and does for users what ADR 10 does for macros in its point 6.

## Context

A mention is how a text reaches somebody: Jira and Confluence notify the user. atldc sent `[~kim]` as text, and a
mention that it read was a loss, so a comment with one could not be changed without `--allow-loss`.

On the public servers of the Apache Software Foundation, 73 of 648 comments by people on issues have a mention, and
39 of the last 400 changed pages. Of 50 pages, 7 have one, with 12 different users at most, and all of them are
stored by the key of the user.

Measured with Jira 9.12:

- The wiki markup for a mention is `[~kim]`, in capitals or not. Jira shows the display name.
- For a name that no user has, and for the key of a user, Jira takes the text and shows it as it is. Nobody is told.
- User names can have spaces, dots, `@`, quotes and most other signs. In a mention `#`, `|`, `^` and `{` do not work.
- In the text of a link and in code there are no mentions. `[text|~kim]` shows the display name and not the text.

Confluence 9.2 takes `<ri:user ri:username="kim" />` and stores the key in its place. `GET /rest/api/user?key=` gives
the name, but a server can refuse it with a 403, as that of Apache does to those who are not logged in.

Confluence 9.2 also finds users with the CQL field `user.fullname`: `user.fullname ~ "kim le"` gives those with a word
that starts with `kim` and one that starts with `le`, in capitals or not, in the display name or the user name. The
documentation of CQL for Data Center does not name this field.

## Decision

1. **`[~kim]` in Markdown is a mention, on Jira and on Confluence.** It is what Jira itself uses, so models know it.
   In code it stays text, and so does `\[~kim]`.
   Words in parentheses behind it are text, like a role: `[~kim](QA)`. It is the text of a link only if they are a
   target that atldc can link to, as in `[~kim](https://a.b)`, or an address with `://`, which a page can have a link to
   already.
2. **`read` gives a mention in the same form**, and it is no loss. Text that only looks like one gets a backslash.
3. **For a key, `read` asks the server for the name, once for each user.** `--json` asks for nothing.
4. **A user without a name is `[~userkey:KEY]`**: one that the server does not have any more, and all that are left
   once a question has failed. It is written again as the same key. A failure does not hide the page; its reason is
   in the head.
5. **The head of a page or comment has a line with the display names**: `Mentioned: Kim Lee (kim)`. The answer for
   the key has them anyway. An issue has no such line: of 124 mentioned users in 69 issues, 107 are printed there
   already, as an author, the assignee or the reporter, and each of the others would cost a question.
6. **`write` asks for each user that it is to mention, before it sends anything**, and refuses one that the server
   does not have. It names up to ten that match, so that `[~Kim Lee]` gives the user name of somebody whose display name
   is known. A mention of nobody looks right to the one who sends it, so without the question nobody would notice.
   On Confluence, a search that fails leaves only the list out, and the refusal stays the answer.
   This holds for every name in `[~…]`, also for one like `Kim [ACME]` or `R&D Kim`: a display name can have signs that
   no mention can have. `preview` names such a name as simplified. If a user really has it, `write` refuses it too, and
   on Confluence gives the form with the key.
7. **A user whom the replaced text mentions already is not asked for**, so that a text with somebody who left can be
   changed. A key that this text lacks is asked for, as Confluence 9.2 takes a key that nobody has too. As `read` gives
   a key where the server does not give the name, `write` refuses it only if the answer is that there is no such user.
8. **`preview` does not ask if a user exists**, as for macros. In a field, `issue edit` does, as for every value of a
   field.
9. **An update of a page or of a comment on it compares users by their key**, as the old text has keys and the new one
   names. If the new text has a mention by name, atldc asks for the names of the keys in the old text, each once and
   only until it has found all names of the new one. `preview` does so too. A user who is found keeps the key, also in a
   line that is converted.
10. **If the server gives no names, an update with a mention by name fails and changes nothing.** It is open then if the
    user is a new one. A text with keys only, as `read` gives it in this case, needs no names and works.

## Consequences

- A page with 12 mentions costs up to 12 more requests to read, and up to 12 to change if the new text has a mention by
  name. Each user who is new there costs one more. Without a mention by name a change costs none.
- Signs that a name can have on Jira but that are marks in Markdown, such as `*`, `<` or a backtick, make no mention.
  On Jira such a mention is read as `@name` and stays a loss, and one that is written is refused.
- In the title of an `expand` or of a panel on Jira a mention is text, which the servers do not take for one. The same
  is true in the text of a link, which stays a link. Both are named as simplified.
- On Confluence, a link to a user with a text of its own is a loss too. As a mention it would show the name, as Jira
  does in any case.
- A user can exist and still not be told: one who left, or who may not see the page or issue. atldc does not check
  that.

## Alternatives rejected

- **`@kim`.** It is in many texts that mention nobody: mail addresses, decorators, names of packages.
- **The display name in the text, as in `[~kim Kim Lee]`.** It would no longer be what Jira takes, and somebody would
  have to keep the two alike.
- **The key only.** Nobody can write one by hand, and a reader learns nothing from it.
- **Sending a mention of nobody, with a note.** The text is then on the server, and those who got it have been told.
