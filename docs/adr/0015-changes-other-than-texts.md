# 15. Changing what is not a text

Date: 2026-12-28

## Status

Accepted. Adds commands to those of ADR 2 and ADR 11.

## Context

atldc could write texts and nothing else. To move an issue on, assign it or link it, or to rename a page, an agent had
to call the REST API by itself, past the permission grades.

What people do most was counted on the public servers of the Apache Software Foundation on 2026-12-28, without the
changes that bots made. In 480 issues with a change in the last eight days, people changed these in the last three
months:

| What | Changes | Part of the issues |
|---|---|---|
| Links to other issues | 355 | 32 % |
| Status | 326 | 47 % |
| Description | 222 | 25 % |
| Assignee | 199 | 37 % |
| Resolution | 188 | 39 % |
| Fix version | 149 | 28 % |
| Title | 43 | 6 % |
| Affected version | 39 | 8 % |
| Labels | 29 | 6 % |
| Attachments | 28 | 2 % |

Of the 400 pages that were changed last, 144 have labels and 132 have attachments.

Two shapes were compared on 2026-12-28 by giving claude-haiku-5-5 the help text and one of 20 tasks per call, five times
each. An answer that says the same with the issues of a link the other way round counts as correct:

| Shape | Correct |
|---|---|
| A command for each: `issue transition`, `issue edit`, `page rename`, `page move`, `page label` | 90 of 100 |
| All of them as options of `issue update` and `page update` | 92 of 100 |

In both, all five calls that were to empty a field left out the `=` of `--set Assignee=`.

Two shapes for a link to a web page were compared in the same way, with ten tasks:

| Shape | Correct | Gave the page its title, which it had seen |
|---|---|---|
| `issue link-url <ISSUE> <URL>` | 50 of 50 | 5 of 5 |
| `issue link <ISSUE> <URL>`, beside `issue link <ISSUE> <RELATION> <ISSUE>` | 49 of 50 | 3 of 5 |

Measured with Jira 9.12 and Confluence 7.19 and 9.2:

- A status is no field. It changes by a transition, and which ones there are depends on the present status.
- Jira takes `1,5h` for 15 hours of work, and has a setting for what a number without a unit is. It answers a start in
  another form than its own with a 500. An issue has its first 20 work logs only, the list of them has all.
- Jira answers a new project or a new parent of an issue with 204 and changes neither. No call of its REST API moves an
  issue to another project.
- The field for the sprint takes a number, and only if the edit screen of the project has it. The screen lacks it if the
  project was made without a board. The API of the boards takes a sprint for every issue but a sub-task, which it leaves as
  it is with a 204.
- The field for the epic works only if the edit screen has it too. The API of the boards takes an epic without that, and
  answers 400 for a sub-task and for an epic. Its documentation wants the right to edit the issue.
- Two sprints can have the same name, and one sprint can be on several boards. A closed sprint takes no issue, and stays
  with those that it had.
- Jira answers 201 to a request for a link that is there already, and makes nothing. The same link the other way round
  is a second one.
- Jira has the links to web pages in an answer of their own. It wants a title for each, and makes a second link if there
  is one to the same page.
- Confluence moves no page to another space by REST, and answers an attempt with a 500 that gives no reason. The same
  goes for a page that is to be below itself.
- Confluence keeps the body of a page if a change of the title or parent has none.
- Confluence makes two labels of one with a space, and makes capitals small.
- Confluence 9.2 answers a new label with one of `. : ; ! ? & # * ^ @ ( ) [ ] < >` in it, with a `~` in front or with
  more than 255 characters with a 500 that gives no reason. It takes all other ASCII signs, such as `/` and `+`, but
  makes two labels of one with a comma.
- Confluence 9.2 has no call in its REST API that copies a page. Its browser copies the body, the attachments and the
  labels, and neither comments nor restrictions.
- Confluence 9.2 stores a body that it gave as it is, but for the order of the attributes of a macro. It ignores labels
  that come with a new page. A link that names no space means the one of the page that has it, so in another space it
  leads to no page or to a wrong one. 118 of the 400 pages have such a link.
- The macro `pagetree` has `@self`, `@parent`, `@home` or `@none` for its root, and `children` has `/` for the top of the
  space. Both are stored as a link to a page of this title. If the link names another space, Confluence 9.2 shows an
  error in place of the macro.
- A page also has the restrictions of who can view the pages above it. Confluence 9.2 gives these with the page in one
  answer, each at the page that it belongs to.
- Of the 132 pages with attachments, 60 have one that the body does not name. All attachments of a page have less than
  50 MB together, but for two pages with 1,100 files and 760 MB.
- Confluence 9.2 deletes an attachment with all its versions at once. It can also delete one earlier version alone, so the
  number of the present one does not say how many there are.
- Unicode has two forms of a name such as `é.pdf` or `보고.pdf`, and files from macOS come with the longer one. Confluence
  9.2 stores a name in the form that it gets, and finds it by this form only. The same name in the other form makes a
  second file, or gives the first one another name if it comes as a new version.
- Both choose the type of an attached file by its name if the request says `application/octet-stream`. Jira then shows
  an image with a preview. A name without an ending gets `text/html` in Jira, which serves it as a download.
- Jira says how large a file may be. It answers one that is a byte larger with a 404, and closes the connection while a
  much larger one is sent.
- Jira ends the name of a file at a `"` before a `;`, and drops the spaces around it.
- A mail program can leave a name such as `=?UTF-8?B?67O06rOg?=.pdf`. Confluence 9.2 decodes such a word and drops what is
  right after it, here `.pdf`, or answers 400 if it cannot.

## Decision

1. **Each kind of change is a command of its own.** `update` stays what replaces a text. A command that takes both the
   status and the description would need several requests, and could fail after the first.
2. **`issue edit` changes fields**: `--set FIELD=VALUE`, and `--add` and `--remove` for one value of a field with
   several. The field is given by the name or id that `read` shows, and the value as `read` shows it. atldc
   gives it the form that the REST API wants. `FIELD=` empties a field, and a call without the `=` is refused.
   A value can be given by its id too, and a name counts before an id. What two values fit, such as the name of one that
   is the id of the other, is refused with both as `NAME (id N)`, and in this form each is taken. `--remove` takes what
   the issue has, also if the field does not allow it any more. An archived version stays with its issue: Jira 9.12 answers
   a request to remove one with success and keeps it. So `--remove` refuses it, and the output shows it after a `--set`, as
   it does a closed sprint. Refused is what the output could not show as it is: the value `-`, which stands for an empty
   field, an empty value beside a comma or in `--add` and `--remove`, and a value to add and to remove in one call.
   A field with several lines of text takes Markdown. What the text loses in the conversion stands in the line of the
   change as `simplified: …`, and with `--json` also in the requests of a `preview`.
   What JQL calls the fields of Jira itself works too, such as `due`, and so does `cf[10001]`. `Sprint`, `Epic Link`,
   `Watchers` and the names in the help, such as `Due Date`, work whatever the language of the server is. The own name of
   a field comes before these. Of fields with one name, the one on the edit screen is meant. If that leaves several, the
   refusal has their ids.
   The watchers count as a field with several values, although Jira has them apart, so that they need no command.
   `issue create` takes `--set` too. It then asks the server for the fields of the new issue, also in a `preview`, and
   refuses if one is missing that has to be there. `--parent` makes a sub-task.
3. **`issue transition --to` takes the name of the new status**, or the name or id of the transition. `read issue show`
   lists what is possible, and each entry of that list is taken as it is. If several transitions fit, atldc refuses and
   lists them with their ids. A field that the transition needs has to be given only if the issue has no value for it.
   An issue that has the status already is no change if no transition leads back to it. With `--set` it is then refused,
   as only a transition can take the values along.
4. **`issue link` and `issue unlink` read as a sentence**: `PROJ-1 "is blocked by" PROJ-2`. A link that is there already
   is no change, and atldc says so. Types of links can share a phrase. Then it is refused, with the phrases that name the
   type too, such as `"causes (Incident)"`, and both commands take those.
   `issue link-url` and `issue unlink-url` do the same for web pages, such as those of Confluence. Without `--title` the
   link shows the URL: to ask Confluence for the title of a page takes another token. `read issue show` gives these links
   as a field, also with `--json`, where it is `remotelink`. If the server does not give them, the field has the reason.
   Apps make such links too, as Confluence does for a page that mentions the issue. These have an id and a relationship
   that `link-url` cannot give, so atldc says that an app made them, and does not advise to remove one for another title.
5. **A value that the server does not know is refused with those that it has**: fields, options, statuses, relations and
   users. Only the next statuses, in `read issue show`, and the fields of a new issue, in `read issue fields`, are listed
   without a refusal. Jira gives no fields at all for an issue that the token cannot edit, and the refusal then says that.
6. **`page rename`, `page move` and `page label`** change the title, the parent and the labels, and never the body.
   They need no hash, as no text is lost. A title that the space has already and a place that a page cannot have are
   refused before anything is sent, with the reason that the server does not give. The title and the parent that the page
   has already are no change, and nothing is sent: Confluence 9.2 answers with success and makes no version.
   A label is shown in small letters, as the server stores it. A new one with a space, with a sign that Confluence cannot
   take or with too many characters is refused, and a comma separates several, as in the value of a field.
   A move is refused if a page above restricts who can view the page and is not above the new place, for the reason in
   point 17, and `--allow-loss` moves it all the same.
7. **`issue attach` and `page attach` send files as they are.** A page has one file of each name, so another one is
   refused without `--new-version`, which keeps the old one as an earlier version. An issue can have several.
   A name in another Unicode form is the same one, and the file keeps the form that it has on the page.
   All files are read before the first is sent. A file that is too large for Jira is refused, and so is a name that
   the server would change.
8. **`preview` asks the server** and shows each change as `old -> new`. With `--json` these lines are in `changes` beside
   the `requests`, and those of a `write` in `changed` beside the `responses`.
9. **`read page history` lists the versions of a page, and `read page show --version` shows an old one**, without a hash.
   **`page restore` brings its body back.** It sends the old body as the server gives it, not from Markdown, so that
   nothing is lost. The request is that of `page update`, so it needs the hash of the present body, as ADR 11 says, takes
   a `--note`, and is refused if somebody was faster.
   - The title stays. The output says so if the old version had another one, and `page rename` changes it.
   - The output names the attachments that the old body refers to and the page does not have, and the images that nothing
     shows any more. Neither is a reason to refuse, as the version that is replaced stays in the history.
   - The present version, and an old one with the same body, are no change.
10. **`read issue attachments` and `read issue attachment` do for issues what ADR 12 decides for pages.** Several files
    of an issue can have one name. The newest is saved, as Jira shows that one in a text, and the output gives the ids
    of the others. An id can stand in place of the name. What is the name of one file and the id of another is refused,
    and the refusal gives both as `NAME (ID)`, which the commands take too. For both products, a name in another Unicode
    form counts if no file has it in the given one.
11. **`issue delete-attachment` and `page delete-attachment` take back what was attached.** They need `allow_delete`,
    as Jira has no trash. In 200 issues of the Apache Software Foundation with attachments, people had added 384 files
    and removed 38. If several files of an issue have the name, the refusal gives their ids. The preview shows
    the size, the author and the date, and no hash is needed. On a page it also shows how many earlier versions go
    along.
12. **`issue log-work` takes a time with units only, and a start with its time zone.** Its comment can have no images.
    Its `preview` shows what is sent, as that of a comment does. `read issue worklog` lists what is logged.
13. **A sprint is given by its name**, which has to be one of the active and future sprints on the boards of the project,
    or by its id. If the edit screen lacks the sprint or the epic, the API of the boards gets it in a request of its
    own.
14. **`issue edit` and `issue transition` take several issues.** atldc reads all of them before the first change, and
    changes none if one cannot be changed. The refusal has the reason for each. Each issue is a request of its own, and
    after a failure atldc says which ones were changed. All issues of a call are on one server.
15. **`issue rank` puts issues before or after another one**, in the order given. The order holds for all boards and for
    the backlog, as Jira has only one.
16. **What Jira has only in a browser is refused with the address of the page**: another project, another parent,
    another type for a sub-task, and for other issues the types that Jira does not offer.
17. **`page copy` makes a new page from the body as the server has it**, not from Markdown, so that nothing is lost. It
    goes beside the copied page, below `--parent`, or without a parent into another `--space`.
    - All attachments go along, each with its type, as a macro can show one that the body does not name. They are read
      before the page is made, also by a `preview`. If one cannot be read, or the server would change its name, nothing is
      made. The same goes for more than 256 MB together, as they are in the memory. The refusal then has the address for a
      browser.
    - All labels go along, as in a browser. atldc cannot know that one such as `template` is meant for the copied page
      only. The output names them, and `page label` removes one.
    - Only a link that names no space changes, and only in another space: it gets the key of the one that it meant.
      The words of `pagetree` and `children` that are no title stay.
    - Comments, restrictions and earlier versions stay behind, and the output says so.
    - A copy that would lose a restriction of who can view the page is refused, as what others have read cannot be taken
      back. That is one of the page itself or of a page above it, if this page is not above the copy too. The refusal, also
      of a `preview`, names those who can view the page, and `--allow-loss` copies it all the same. A page of which the
      server does not say who can view it counts as restricted. A restriction of who can edit is no reason to refuse.
18. **None of the others needs `allow_delete`.** These changes can be taken back by the same command or its opposite, or an
    attached file by the one that deletes it. The exceptions:
    - Logged work.
    - A removed link to a web page that another app had made.
    - A new version of a file. `page delete-attachment` takes the earlier ones along, and `read` saves the present one
      only. An earlier file has to come from a browser or from the caller, and `--new-version` makes it the present one.

## Consequences

- An agent needs one call for each kind of change, so closing an issue with a comment takes two.
- Nothing protects a field that somebody else has changed since it was read, other than a text. Jira keeps the old value
  in the history of the issue, which `read issue history` shows.
- Fields of apps that want a form of their own cannot be set. atldc says so.
- Confluence 7.19 and 9.2 list the versions only in the part of the REST API that they call experimental. Another
  release can do without it.
- Work that is logged by mistake has to be corrected in the browser. The `preview` shows the time and the start.
- The server can still refuse one of several issues for a reason that it does not give before, such as a missing right.
  Those before it are then changed.
- `issue rank` shows the new place only. Jira gives the old one as a sort key, which says nothing to a reader.
- A sprint costs a request for each board of the project, also if it is given by its id.
- In a copy, a link of the page to itself by its title or id still leads to the copied page. The mark of an inline comment
  stays in the body and refers to no comment there, as in a copy that a browser makes. Text in a macro that names a page
  stays as it is, also in another space.
- atldc goes by the pages, not by the people: a copy is refused also if the new place has a restriction of its own for the
  same people. It does not compare who can view the two spaces.
- Confluence does not say by REST how large a file may be. If the limit is lower now than when a file was attached, a copy
  ends as a draft that only its author sees, or without the file if collaborative editing is off. atldc names what is
  missing.

## Alternatives rejected

- **The JSON of the REST API for fields.** An agent would have to know if a field wants `{"name": …}`, `{"value": …}`
  or a plain text. For `issue create`, `--fields-file` has it, for the fields that `--set` cannot give.
- **An option for each field, such as `--assignee`.** Every Jira has its own fields.
- **A command that lists users.** Who is asked for by a part of the name comes with the refusal.
- **Copying only the attachments that the body names.** A gallery or a diagram of an app would be empty.
- **Copying the restrictions.** They can shut out those for whom the copy is meant, and atldc cannot change them later.
- **The request of Confluence that restores a version**, `POST /rest/experimental/content/{id}/version`. It does not take
  a version number, so it replaces what somebody saves between the check and the request.
- **Images in the comment of logged work.** Such a comment is a line about the time. A comment on the issue takes them.
