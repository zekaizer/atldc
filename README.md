# atldc

Reads and writes Jira and Confluence **Data Center** from the command line, for coding agents and for
people. Text comes out as Markdown and goes in as Markdown.

Tested on Linux with Jira 9.12 and Confluence 7.19 and 9.2. It does not work with Atlassian Cloud.

## Scope

Goals:

- An agent finds, reads and writes issues and pages itself, so that nobody has to copy text for it.
- `atldc --help` is enough to call every command correctly.
- The output does not fill the context of an agent. A long text comes in parts, and a search gives 20 results if
  `--limit` does not say otherwise.
- A change that nobody wants is seen before it is on the server. `preview` shows what `write` would send, and an update
  that would overwrite the change of somebody else, or lose something, is refused.

Not goals:

- Atlassian Cloud, and services other than Jira and Confluence.
- Administration, such as users, permissions and projects, and making versions or sprints. An issue can be given those
  that exist.
- Guesses about the content. atldc shows facts in a fixed form, and what they mean is for the reader to decide.
- An interactive screen in the terminal.
- Control of a browser. If Jira can change something only there, atldc names the page for it.

## Set up

### 1. Install

This needs a current stable Rust and a C compiler.

```bash
cargo install --locked --git https://github.com/zekaizer/atldc atldc
```

### 2. Name the servers

Create `~/.config/atldc/config.toml`:

```toml
[servers.corp]
jira = "https://jira.example.com"
confluence = "https://wiki.example.com"

[servers.legacy]
confluence = "https://old.example.com/confluence"
read_only = true
ca_file = "corp-ca.pem"
```

- A name has lower-case letters, digits and `-`. It can stand for a Jira, a Confluence or both.
- The URL is what stands before `/browse/` in the address of an issue, and before `/display/`,
  `/spaces/` or `/pages/` in that of a page.
- `read_only = true` refuses every `write` to the server.
- `allow_delete = true` lets `write` delete issues, pages, comments and attachments on the server. Without it, atldc
  refuses to.
- `ca_file` is for a server whose certificate the system does not trust. The path starts at the config.
- `confluence_macros` is for a Confluence with an app that draws diagrams from their source, such as PlantUML.
  The code blocks of the language go to a page as the macro of the app, and come back as code blocks:

  ```toml
  [servers.corp.confluence_macros]
  plantuml = "plantuml" # the language and the name of the macro
  ```

### 3. Add the tokens

Jira and Confluence each have their own personal access token, with all the rights of its user:

- **Jira:** your avatar → **Profile** → **Personal access tokens** → **Create token**
- **Confluence:** your avatar → **Settings** → **Personal access tokens** → **Create token**

Make a file that only you can read. atldc refuses any other.

```bash
touch ~/.config/atldc/.env && chmod 600 ~/.config/atldc/.env
```

Put one line in it for each token. The name has the server in capitals, with `_` for `-`:

```
ATLDC_CORP_JIRA_TOKEN=...
ATLDC_CORP_CONFLUENCE_TOKEN=...
ATLDC_LEGACY_CONFLUENCE_TOKEN=...
```

### 4. Check

```bash
atldc read issue search 'assignee = currentUser()' --server corp
```

```bash
atldc read page search 'creator = currentUser()' --server corp
```

The exit code 3 means that the server does not accept the token.

### 5. Set the permissions of an agent

The first word of a command says what it may do: `read` and `preview` never change a server, `write` does.
For Claude Code, in `~/.claude/settings.json`:

```json
{
  "permissions": {
    "allow": ["Bash(atldc read *)", "Bash(atldc preview *)"],
    "ask": ["Bash(atldc write *)"],
    "deny": ["Read(~/.config/atldc/.env)"]
  }
}
```

## Use

```bash
atldc read issue show PROJ-1
```

```bash
atldc read page show https://wiki.example.com/display/DEV/Notes --save notes.md
```

```bash
atldc preview page create --space DEV --title "Notes" --body-file notes.md --server corp
```

To change a page, change the saved file and send it back with the hash that `read` printed:

```bash
atldc write page update 123456 --body-file notes.md --body-hash 32d2e1277b8c18e8
```

`--note "..."` says in the history of the page what the change is about.

Only the parts whose Markdown you have changed are replaced. The others stay as they are, with all that Markdown
cannot hold, such as colours, comments, layouts and macros with a body.

If somebody has changed the page since, or if a part that you have changed loses such a thing, atldc refuses and
says so. What goes together with a text that you have removed is named as `removed with its text`. A link whose
heading is gone stays, and atldc names it. The same goes for the comments on a page. The texts of an issue are
replaced as a whole, so there anything that Markdown cannot hold is refused. `delete` and `delete-comment` need
the hash too.

The images of a text are attached to its issue or page and stay there when the text changes. Such a change names
those that nothing shows any more. This lists all of them, and with `write` it deletes them:

```bash
atldc preview page delete-unused-images 123456
```

`[~kim]` in a text mentions the user `kim`, who gets a notification. The user name is the one in brackets where
`read` prints a user, as in `Kim Lee (kim)`. If the server has no such user, `write` sends nothing and names the users
that match. With `[~Kim Lee]` you thus get the user name of somebody whose display name you know.
On Confluence, `[~userkey:...]` stands for a user whose name the server does not give. It can be written again as
it is.

On a page, `[macro toc]` makes a table of contents, and `[macro status: colour=Green, title=DONE]` a coloured label, also
in a list or a table cell. `read` shows the macros of a page in this form, so to change one, change its values. It works
for each macro of the server that has no body. If the server does not know the macro, a parameter or a value, `write` sends
nothing and names those that it knows. `\[macro toc]` is text.

Confluence and Jira cannot mix checkboxes with other items in one list. atldc splits such a list where the kind
changes, so that the checkboxes stay checkboxes, and names it as `simplified`.

This lists the versions of a page, and shows an old one:

```bash
atldc read page history 123456
```

```bash
atldc read page show 123456 --version 3
```

This brings the body of an old version back as it was, also what Markdown cannot hold. The hash is that of the present
body, which `read page show` prints without `--version`. The title, the labels and the attachments stay as they are:

```bash
atldc write page restore 123456 --version 3 --body-hash 32d2e1277b8c18e8 --note "Undo the last change"
```

This lists all pages below a page, each with its version and the pages above it, but without their bodies:

```bash
atldc read page search 'ancestor = 123456' --limit 200 --json --server corp
```

`read page show` names what is attached to a page. This lists all of it, and saves one file as it is:

```bash
atldc read page attachments 123456
```

```bash
atldc read page attachment 123456 "report 1.pdf" --save report.pdf
```

A file that a program could run, such as `build.sh`, is saved with `.bin` added to its name only.

`read page comments` prints the id of each comment. This answers one of them:

```bash
atldc write page comment 123456 --reply-to 778 --body-file answer.md
```

`read issue attachments` and `read issue attachment` do the same for an issue. Several of its files can have one name.
atldc saves the newest of them, or the one whose id you give in place of the name.

This attaches files as they are. If a page has a file of that name, `page attach` refuses it without `--new-version`,
which keeps the old one as an earlier version:

```bash
atldc write issue attach PROJ-1 "report 1.pdf" build.log
```

`issue delete-attachment` and `page delete-attachment` delete one of them, on a page with all its versions.

This saves the description of an issue, and each comment to a file of its own beside it:

```bash
atldc read issue show PROJ-1 --save PROJ-1.md --with-comments
```

`read issue show` names the statuses that an issue can go to. A field is given by its name and value as they stand there:

```bash
atldc write issue transition PROJ-1 --to Done --set "Resolution=Fixed"
```

```bash
atldc write issue edit PROJ-1 --set "Assignee=kim" --set "Due Date=" --add "Labels=backend"
```

`FIELD=` empties a field. If a value is wrong, atldc names those that the field takes.

Both commands take several issues. atldc checks all of them first, and changes none if it finds one that
cannot be changed:

```bash
atldc write issue edit PROJ-1 PROJ-2 PROJ-3 --set "Sprint=Sprint 2"
```

A sprint is given by its name, as in `--set "Sprint=Sprint 2"`, and `Sprint=` moves the issue to the backlog. Jira has
no way to move an issue to another project or to give a sub-task another parent from outside a browser. atldc then names
the page for it.

This makes a new page from a template or from the last report, with its macros, layout, attachments and labels:

```bash
atldc write page copy 123456 --title "Report 2026-12-28"
```

The new page goes beside the copied one, or where `--parent` and `--space` say. It gets no comments, restrictions or
earlier versions. `page update` then changes parts of it.

If only some people can view the page, and the copy would lose this restriction, atldc refuses and says who they are.
`--allow-loss` copies it all the same. That counts for a restriction of a page above it too, if the copy goes elsewhere.

These change a page but not its body, so they need no hash:

```bash
atldc write page rename 123456 --title "Release notes"
```

```bash
atldc write page move 123456 --parent 1234
```

The pages below a page move along. Confluence takes no parent in another space. If a page above the old place restricts
who can view the page, the move is refused, as others could then read it. `--allow-loss` moves it all the same.

```bash
atldc write page label 123456 --add api,release --remove draft
```

A search shows the status and the assignee of each issue, or the fields that you name:

```bash
atldc read issue search 'sprint in openSprints()' --fields status,priority,due,labels --server corp
```

This lists who changed which field of an issue, with the old and the new value, the newest change first:

```bash
atldc read issue history PROJ-1
```

This logs work on an issue, and `read issue worklog` lists what is logged:

```bash
atldc write issue log-work PROJ-1 --time "1h 30m" --started 2026-12-27T09:00+09:00
```

This puts issues at another place in the backlog and on the boards, in the order given:

```bash
atldc write issue rank PROJ-7 PROJ-8 --before PROJ-1
```

A link between two issues reads as a sentence, and `unlink` takes the same one:

```bash
atldc write issue link PROJ-1 "is blocked by" PROJ-2
```

`link-url` and `unlink-url` do the same for a web page, such as one of Confluence:

```bash
atldc write issue link-url PROJ-1 "https://wiki.example.com/pages/viewpage.action?pageId=123456" --title "Deploy guide"
```

This makes a sub-task, and `read issue show PROJ-1` names it with its status:

```bash
atldc write issue create --project PROJ --type Sub-task --title "Write tests" --parent PROJ-1
```

A project can need fields that `issue create` has no option for. This lists them. `--set` takes their values as in
`issue edit`, and `--fields-file` takes a JSON object in the form of the REST API:

```bash
atldc read issue fields --project PROJ --type Bug
```

A ` ```mermaid ` block becomes an image of the diagram on the server, and `--save` turns that image back into
the block. The image keeps the source in the form of [docs/svg-source.md](docs/svg-source.md). It has the look
of atldc, unless the block names a theme of Mermaid or colors of its own. If `confluence_macros` names a macro
for `mermaid`, a page gets that instead.

An attached image is shown in at most 1000 × 800 pixels, but the height makes none narrower than 400 pixels. No image
gets larger than it is. `![|600](a.png)` gives an image a width of your own. The file of a Mermaid diagram has twice
the size of the diagram, so that a copy of the image stays sharp.

Texts look as the server shows them by itself, except for what is hard to see there. In Confluence, inline code has
a grey background and `<mark>` a pale yellow one. Jira has no background for a part of a line, so inline code is
teal there and `<mark>` is lost. Callouts have the colors that they have on GitHub: `> [!NOTE]` is blue, `[!TIP]`
green, `[!IMPORTANT]` purple (blue in Confluence), `[!WARNING]` yellow and `[!CAUTION]` red. The colors are in
[themes/default](themes/default).

`preview` shows what `write` would send. `atldc --help` lists every command and option.
