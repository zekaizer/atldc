use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use url::Url;

use crate::fields::Entry;
use crate::parts::Part;
use crate::servers::{Call, Product};
use crate::worklog;

/// Every command is written out in full. In a trial with a small model, "preview takes the same commands as write"
/// made it call `atldc preview write page comment`.
const HELP: &str = "\
Jira and Confluence Data Center for coding agents

Usage: atldc <read|preview|write> <issue|page> <COMMAND> [OPTIONS]

  read     Show and search. Never changes the server.
  preview  Show what a write would send. Never changes the server.
  write    Send the change to the server.

Commands:
  atldc read issue show <ISSUE> [--fields <NAME,...>] [--save <FILE.md> [--with-comments]]
                                     Fields, and description and comments as Markdown. --save copies the description to a
                                     file, and with --with-comments also each comment
  atldc read issue comment <ISSUE> <COMMENT>
                                     One comment, as Markdown. To copy or change it, add --save <FILE.md>
  atldc read issue attachments <ISSUE>
                                     All files that are attached to an issue
  atldc read issue attachment <ISSUE> <NAME> --save <FILE>
                                     Write one of them to a new file, as it is. NAME can also be its id. If several have
                                     the name, it is the newest
  atldc read issue history <ISSUE>   Who changed which field and when, with the old and the new value
  atldc read issue worklog <ISSUE>   All work that is logged, with its comments as Markdown
  atldc read issue search <JQL> [--fields <NAME,...>]
                                     Key, status, assignee and summary. For others name them: --fields status,priority,due
  atldc read issue fields --project <KEY> --type <TYPE>
                                     The fields that a new issue can have, and which it needs. For a type that the project
                                     does not have, the types that it has
  atldc read page show <PAGE> [--version <N>]
                                     Version, labels, names of attachments, and body as Markdown. To copy or change a page,
                                     add --save <FILE.md>
  atldc read page history <PAGE>     All versions, with the date, author and note of each. page show --version <N> shows
                                     one, and page restore brings its body back
  atldc read page attachments <PAGE>
                                     All files that are attached to a page
  atldc read page attachment <PAGE> <NAME> --save <FILE>
                                     Write one of them to a new file, as it is
  atldc read page comments <PAGE>    All comments, as Markdown
  atldc read page comment <PAGE> <COMMENT>
                                     One comment, as Markdown. To copy or change it, add --save <FILE.md>
  atldc read page search <CQL>       With --json also the version of each page and the pages above it. 'ancestor = 123456'
                                     finds all pages below a page
  atldc <preview|write> issue create --project <KEY> --type <TYPE> --title <TEXT> [--parent <ISSUE>] [--body-file <FILE>] [--set <FIELD=VALUE>]... [--fields-file <FILE.json>]
                                     --set gives it labels, a priority, an epic and so on, as with issue edit. With
                                     --parent and the type for it, such as Sub-task, it is a sub-task of that issue
  atldc <preview|write> issue comment <ISSUE> --body-file <FILE>
  atldc <preview|write> issue log-work <ISSUE> --time <TIME> [--started <WHEN>] [--body-file <FILE>]
                                     The body is a comment. The remaining estimate gets smaller by the time
  atldc <preview|write> issue update <ISSUE> --body-file <FILE> --body-hash <HASH> [--allow-loss]
                                     Replace the description
  atldc <preview|write> issue update-comment <ISSUE> <COMMENT> --body-file <FILE> --body-hash <HASH> [--allow-loss]
  atldc <preview|write> issue transition <ISSUE>... --to <STATUS> [--set <FIELD=VALUE>]...
                                     Move issues to another status. issue show lists those that one can go to
  atldc <preview|write> issue edit <ISSUE>... [--set <FIELD=VALUE>]... [--add <FIELD=VALUE>]... [--remove <FIELD=VALUE>]...
                                     Change fields other than the description: Summary (its title), Assignee, Priority,
                                     Labels, Due Date, Sprint, Epic Link, Issue Type, Fix Version/s, Component/s, ...
                                     --add and --remove also take Watchers
                                     The project of an issue and the parent of a sub-task can only be changed in a browser;
                                     --set refuses them with the URL of the page for it
  atldc <preview|write> issue rank <ISSUE>... (--before <ISSUE> | --after <ISSUE>)
                                     Put issues before or after another one on the boards and in the backlog, in the
                                     order given. issue search shows the present order with 'ORDER BY Rank'
  atldc <preview|write> issue link <ISSUE> <RELATION> <ISSUE>
                                     Reads as a sentence: PROJ-1 blocks PROJ-2, PROJ-1 \"is blocked by\" PROJ-2
  atldc <preview|write> issue unlink <ISSUE> <RELATION> <ISSUE>
  atldc <preview|write> issue attach <ISSUE> <FILE>...
                                     Attach files as they are
  atldc <preview|write> issue link-url <ISSUE> <URL> [--title <TEXT>]
                                     Link it to a web page, such as one of Confluence. The link shows TEXT, or the URL if
                                     there is none
  atldc <preview|write> issue unlink-url <ISSUE> <URL>
                                     link-url cannot make a link again that another app made, such as Confluence for a
                                     page that mentions the issue
  atldc <preview|write> issue delete <ISSUE> --body-hash <HASH>
                                     With its comments and attachments, for good
  atldc <preview|write> issue delete-comment <ISSUE> <COMMENT> --body-hash <HASH>
  atldc <preview|write> issue delete-attachment <ISSUE> <NAME>
                                     For good. NAME can also be its id, which it must be if several have the name
  atldc <preview|write> issue delete-unused-images <ISSUE>
                                     Attached by atldc and shown in no text of the issue, for good
  atldc <preview|write> page create --space <KEY> --title <TEXT> [--parent <PAGE>] --body-file <FILE>
  atldc <preview|write> page copy <PAGE> --title <TEXT> [--space <KEY>] [--parent <PAGE>] [--allow-loss]
                                     A new page like this one, such as a template or the last report. It keeps macros,
                                     layout, attachments and labels; page update then changes parts. It goes beside this
                                     page, below --parent, or without a parent into --space. If the copy would lose a
                                     restriction of who can view the page, it is refused without --allow-loss
  atldc <preview|write> page comment <PAGE> --body-file <FILE> [--reply-to <COMMENT>]
  atldc <preview|write> page update <PAGE> --body-file <FILE> --body-hash <HASH> [--allow-loss] [--note <TEXT>]
                                     Change the body. FILE has all of it, and only the parts whose Markdown differs are
                                     replaced: macros, colours, comments and layouts in the others stay. Those of a text
                                     that FILE has not any more go with it, and the answer names them. It also names the
                                     links that have lost their heading. read page history shows the note
  atldc <preview|write> page update-comment <PAGE> <COMMENT> --body-file <FILE> --body-hash <HASH> [--allow-loss]
  atldc <preview|write> page restore <PAGE> --version <N> --body-hash <HASH> [--note <TEXT>]
                                     Bring the body of an old version back, with its macros and layout. HASH is that of
                                     the present body. The title, the labels and the attachments stay as they are now
  atldc <preview|write> page rename <PAGE> --title <TEXT>
  atldc <preview|write> page move <PAGE> --parent <PAGE> [--allow-loss]
                                     Below another page of the same space. The pages below it move along
  atldc <preview|write> page label <PAGE> [--add <LABEL>]... [--remove <LABEL>]...
                                     Several labels at once: --add a,b
  atldc <preview|write> page attach <PAGE> <FILE>... [--new-version]
                                     Attach files as they are. If the page has a file of that name, it is refused without
                                     --new-version, which keeps the old one as an earlier version
  atldc <preview|write> page delete <PAGE> --body-hash <HASH>
                                     To the trash of its space
  atldc <preview|write> page delete-comment <PAGE> <COMMENT> --body-hash <HASH>
  atldc <preview|write> page delete-attachment <PAGE> <NAME>
                                     To the trash of its space, with all its versions
  atldc <preview|write> page delete-unused-images <PAGE>
                                     Attached by atldc and shown neither in the page nor in its comments. Old versions
                                     and other pages lose them too

To change a text, which is a page, a comment or the description of an issue:
  atldc read page show 123456 --save page.md
                                     Prints the body hash. Now edit page.md
  atldc write page update 123456 --body-file page.md --body-hash <HASH>

<ISSUE> is an issue key or its URL. <PAGE> is a page id or its URL. <COMMENT> is the id of a comment.
<ISSUE>... is one or more, as in PROJ-1 PROJ-2. All of them are checked before the first one is changed.
The same id can exist on several servers, as a different issue or page.
A name or value that the server does not know is refused, with those that it has: fields and their values, statuses,
sprints, relations of links and users. read issue show also lists the next statuses, and read issue fields what a new
issue can have. For the others there is no command to list them.

Options:
  --server <NAME>      The server to use. Needed with several servers unless you pass a URL; without it atldc
                       refuses and lists the servers
  --part <N|all>       Which part of a long text to print, 1 if not given; the output says how many there are
  --save <FILE.md>     With show or comment: write the whole body of the page or comment, or description of the issue,
                       in Markdown, to a new file instead of printing it, with its attached SVG, PNG, JPEG, GIF, WebP
                       and BMP images beside it.
                       An image that is alone in its paragraph and was drawn from a code block becomes that code block.
                       With attachment: write that to the new FILE, which must end in .txt, .md, .log, .csv, .pdf, .doc,
                       .docx, .xls, .xlsx, .ppt, .pptx, .zip, .gz, .tar, .7z or .bin or as an image does. For any other
                       kind add .bin, as in build.sh.bin
  --with-comments      With --save: also write each comment to a file of its own beside FILE.md
  --fields <NAME,...>  Of the fields, show only these, by name or id, also if they are empty. The description and the
                       comments of an issue are shown all the same. A search takes the names of JQL too, always shows key
                       and summary, and gives these fields with --json as well
  --limit <N>          Most results a search returns, 20 if not given
  --json               Print JSON instead of text, always in full
  --body-file <FILE>   Read the body from FILE, or from stdin with -. It is always Markdown: storage format and wiki markup
                       would show as plain text. SVG, PNG, JPEG, GIF, WebP and BMP files that it shows by a relative path
                       are attached. A ```mermaid block is attached as an image of the diagram.
                       On a page, a block in a language of confluence_macros in config.toml is sent as that macro instead.
                       On a page, [macro toc] makes a table of contents and [macro status: colour=Green, title=DONE] a
                       coloured label, also in a list or a table cell. [macro NAME: KEY=VALUE, KEY=VALUE] is any other
                       macro without a body. Of a value, a backslash is a part like any other. write refuses what the
                       server does not know, and names what it knows.
                       [~kim] mentions the user kim, who is notified. The name is the one in brackets where read prints
                       a user, as in Kim Lee (kim). write refuses a name that no user has, with the users that match: if
                       you know only the display name, write [~Kim Lee] in full to get the user name. \\[~kim] mentions
                       nobody
  --body-hash <HASH>   The hash that read prints with the body that is to be replaced or deleted. If the body on the
                       server has another hash by now, nothing is changed
  --allow-loss         Replace a body although it has something that Markdown cannot hold, which is then gone. Without
                       this it is refused, with a list of what that is. Of a page or a comment on it, that counts only
                       in the parts that are replaced. With page copy and page move: go on although a restriction of who
                       can view the page, its own or that of a page above it, does not hold at the new place
  --set <FIELD=VALUE>  Give a field this value, both as issue show prints them: \"Priority=High\", \"Labels=a, b\". A user can
                       be given by the user name alone, or as currentUser(), and a sprint by its name or id. \"Assignee=\"
                       empties the field, and \"Sprint=\" moves the issue to the backlog
  --add <FIELD=VALUE>, --remove <FIELD=VALUE>
                       Add a value to a field that can have several, such as labels, or remove it. The others stay
  --time <TIME>        In weeks, days, hours and minutes, each with its unit: \"1h 30m\", \"2d\"
  --started <WHEN>     When the work began, with the time zone: 2026-12-27T09:00+09:00. Now if not given
  --fields-file <FILE.json>
                       More fields of the new issue, by id, as a JSON object in the form of the REST API:
                       {\"customfield_10001\": {\"value\": \"Core\"}, \"labels\": [\"a\"]}
  -h, --help           Print help
  -V, --version        Print version

Exit codes: 0 done, 1 failed, 2 refused and nothing changed, 3 token not accepted, 4 not found, not visible to you or
refused by the server (403), 5 rate limit
Servers are in ~/.config/atldc/config.toml, their tokens in .env beside it. write deletes only on a server that has
allow_delete = true there.
";

/// Options exist only on the last word: a permission rule matches the start of the command line, so nothing may come
/// before the grade.
#[derive(Parser)]
#[command(
    version,
    override_help = HELP,
    override_usage = "atldc <read|preview|write> <issue|page> <COMMAND> [OPTIONS]",
    disable_help_subcommand = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub grade: Grade,
}

#[derive(Subcommand)]
pub enum Grade {
    /// Show and search. Never changes the server.
    #[command(subcommand)]
    Read(Read),
    /// Show what a write would send. Never changes the server.
    #[command(subcommand)]
    Preview(Change),
    /// Send the change to the server.
    #[command(subcommand)]
    Write(Change),
}

#[derive(Subcommand)]
pub enum Read {
    /// Jira issues
    #[command(subcommand)]
    Issue(ReadIssue),
    /// Confluence pages
    #[command(subcommand)]
    Page(ReadPage),
}

#[derive(Subcommand)]
pub enum ReadIssue {
    /// Fields, and description and comments as Markdown
    Show {
        /// Issue key or URL
        issue: String,
        /// Of the fields, show only these, by name or id, also if they are empty
        #[arg(long, value_name = "NAME,...", value_delimiter = ',', conflicts_with = "json")]
        fields: Vec<String>,
        /// With --save, also write each comment to a file of its own beside it
        #[arg(long, requires = "save")]
        with_comments: bool,
        #[command(flatten)]
        cut: Cut,
        #[command(flatten)]
        common: Common,
    },
    /// One comment, as Markdown
    Comment {
        /// Issue key or URL
        issue: String,
        /// The id of the comment
        #[arg(value_parser = id)]
        comment: String,
        #[command(flatten)]
        cut: Cut,
        #[command(flatten)]
        common: Common,
    },
    /// All files that are attached to an issue
    Attachments {
        /// Issue key or URL
        issue: String,
        #[command(flatten)]
        parts: Paged,
        #[command(flatten)]
        common: Common,
    },
    /// Write a file that is attached to an issue to a new file, as it is
    Attachment {
        /// Issue key or URL
        issue: String,
        /// The name of the attachment, or its id
        name: String,
        /// The new file
        #[arg(long, value_name = "FILE", conflicts_with = "json")]
        save: PathBuf,
        #[command(flatten)]
        common: Common,
    },
    /// Who changed which field and when, with the old and the new value
    History {
        /// Issue key or URL
        issue: String,
        #[command(flatten)]
        parts: Paged,
        #[command(flatten)]
        common: Common,
    },
    /// All work that is logged, with its comments as Markdown
    Worklog {
        /// Issue key or URL
        issue: String,
        #[command(flatten)]
        parts: Paged,
        #[command(flatten)]
        common: Common,
    },
    /// Issues that match a JQL query
    Search {
        #[arg(value_name = "JQL")]
        query: String,
        /// Show these fields in place of status and assignee, by name, by id or as JQL calls them
        #[arg(long, value_name = "NAME,...", value_delimiter = ',')]
        fields: Vec<String>,
        #[command(flatten)]
        paging: Paging,
        #[command(flatten)]
        common: Common,
    },
    /// The fields that a new issue can have, and which it needs
    Fields {
        #[arg(long, value_name = "KEY")]
        project: String,
        #[arg(long = "type", value_name = "TYPE")]
        kind: String,
        #[command(flatten)]
        common: Common,
    },
}

#[derive(Subcommand)]
pub enum ReadPage {
    /// Version, and body as Markdown
    Show {
        /// Page id or URL
        page: String,
        /// Show this version instead of the present one; read page history lists them
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        version: Option<u32>,
        #[command(flatten)]
        cut: Cut,
        #[command(flatten)]
        common: Common,
    },
    /// All versions, with the date, author and note of each
    History {
        /// Page id or URL
        page: String,
        #[command(flatten)]
        parts: Paged,
        #[command(flatten)]
        common: Common,
    },
    /// All files that are attached to a page
    Attachments {
        /// Page id or URL
        page: String,
        #[command(flatten)]
        parts: Paged,
        #[command(flatten)]
        common: Common,
    },
    /// Write a file that is attached to a page to a new file, as it is
    Attachment {
        /// Page id or URL
        page: String,
        /// The name of the attachment
        name: String,
        /// The new file
        #[arg(long, value_name = "FILE", conflicts_with = "json")]
        save: PathBuf,
        #[command(flatten)]
        common: Common,
    },
    /// All comments, as Markdown
    Comments {
        /// Page id or URL
        page: String,
        #[command(flatten)]
        parts: Paged,
        #[command(flatten)]
        common: Common,
    },
    /// One comment, as Markdown
    Comment {
        /// Page id or URL
        page: String,
        /// The id of the comment
        #[arg(value_parser = id)]
        comment: String,
        #[command(flatten)]
        cut: Cut,
        #[command(flatten)]
        common: Common,
    },
    /// Pages that match a CQL query
    Search {
        #[arg(value_name = "CQL")]
        query: String,
        #[command(flatten)]
        paging: Paging,
        #[command(flatten)]
        common: Common,
    },
}

#[derive(Subcommand)]
pub enum Change {
    /// Jira issues
    #[command(subcommand)]
    Issue(ChangeIssue),
    /// Confluence pages
    #[command(subcommand)]
    Page(ChangePage),
}

#[derive(Subcommand)]
pub enum ChangeIssue {
    /// A new issue
    Create {
        #[arg(long, value_name = "KEY")]
        project: String,
        #[arg(long = "type", value_name = "TYPE")]
        kind: String,
        #[arg(long, value_name = "TEXT")]
        title: String,
        /// Issue key or URL of the issue that this one is a sub-task of
        #[arg(long, value_name = "ISSUE")]
        parent: Option<String>,
        /// Description from FILE, or from stdin with -
        #[arg(long, value_name = "FILE")]
        body_file: Option<PathBuf>,
        /// Give a field, by name or id, this value
        #[arg(long, value_name = "FIELD=VALUE")]
        set: Vec<Entry>,
        /// More fields, by id, as a JSON object in the form of the REST API
        #[arg(long, value_name = "FILE.json")]
        fields_file: Option<PathBuf>,
        #[command(flatten)]
        common: Common,
    },
    /// A comment on an issue
    Comment {
        /// Issue key or URL
        issue: String,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        common: Common,
    },
    /// Log work on an issue. The remaining estimate gets smaller by the time
    LogWork {
        /// Issue key or URL
        issue: String,
        /// In weeks, days, hours and minutes, each with its unit: "1h 30m"
        #[arg(long, value_name = "TIME", value_parser = worklog::time)]
        time: String,
        /// When the work began, with the time zone: 2026-12-27T09:00+09:00. Now if not given
        #[arg(long, value_name = "WHEN", value_parser = worklog::moment)]
        started: Option<String>,
        /// A comment from FILE, or from stdin with -
        #[arg(long, value_name = "FILE")]
        body_file: Option<PathBuf>,
        #[command(flatten)]
        common: Common,
    },
    /// Replace the description of an issue
    Update {
        /// Issue key or URL
        issue: String,
        #[command(flatten)]
        replace: Replace,
        #[command(flatten)]
        common: Common,
    },
    /// Replace a comment
    UpdateComment {
        /// Issue key or URL
        issue: String,
        /// The id of the comment
        #[arg(value_parser = id)]
        comment: String,
        #[command(flatten)]
        replace: Replace,
        #[command(flatten)]
        common: Common,
    },
    /// Move issues to another status
    Transition {
        /// Issue keys or URLs
        #[arg(required = true)]
        issue: Vec<String>,
        /// The new status as read shows it, or the name or id of the transition
        #[arg(long, value_name = "STATUS")]
        to: String,
        /// Give a field, by name or id, this value on the way
        #[arg(long, value_name = "FIELD=VALUE")]
        set: Vec<Entry>,
        #[command(flatten)]
        common: Common,
    },
    /// Change fields other than the description
    Edit {
        /// Issue keys or URLs
        #[arg(required = true)]
        issue: Vec<String>,
        #[command(flatten)]
        entries: Entries,
        #[command(flatten)]
        common: Common,
    },
    /// Attach files as they are
    Attach {
        /// Issue key or URL
        issue: String,
        /// The files
        #[arg(required = true)]
        file: Vec<PathBuf>,
        #[command(flatten)]
        common: Common,
    },
    /// Put issues before or after another one on the boards and in the backlog
    Rank {
        /// Issue keys or URLs
        #[arg(required = true)]
        issue: Vec<String>,
        #[command(flatten)]
        place: Place,
        #[command(flatten)]
        common: Common,
    },
    /// Link an issue to another one
    Link {
        /// Issue key or URL
        issue: String,
        /// What the first issue does to the second, such as blocks or "is blocked by"
        relation: String,
        /// Issue key or URL
        #[arg(value_name = "ISSUE")]
        other: String,
        #[command(flatten)]
        common: Common,
    },
    /// Remove the link between two issues
    Unlink {
        /// Issue key or URL
        issue: String,
        /// The relation, as read shows it
        relation: String,
        /// Issue key or URL
        #[arg(value_name = "ISSUE")]
        other: String,
        #[command(flatten)]
        common: Common,
    },
    /// Link an issue to a web page, such as one of Confluence
    LinkUrl {
        /// Issue key or URL
        issue: String,
        /// The URL of the web page
        #[arg(value_parser = web_url)]
        url: Url,
        /// What the link shows; the URL if not given
        #[arg(long, value_name = "TEXT")]
        title: Option<String>,
        #[command(flatten)]
        common: Common,
    },
    /// Remove the link from an issue to a web page
    UnlinkUrl {
        /// Issue key or URL
        issue: String,
        /// The URL of the web page
        #[arg(value_parser = web_url)]
        url: Url,
        #[command(flatten)]
        common: Common,
    },
    /// Delete an issue with its comments and attachments, for good
    Delete {
        /// Issue key or URL
        issue: String,
        /// The hash that read prints with the body that is to be deleted
        #[arg(long, value_name = "HASH")]
        body_hash: String,
        #[command(flatten)]
        common: Common,
    },
    /// Delete a comment, for good
    DeleteComment {
        /// Issue key or URL
        issue: String,
        /// The id of the comment
        #[arg(value_parser = id)]
        comment: String,
        /// The hash that read prints with the body that is to be deleted
        #[arg(long, value_name = "HASH")]
        body_hash: String,
        #[command(flatten)]
        common: Common,
    },
    /// Delete an attachment, for good
    DeleteAttachment {
        /// Issue key or URL
        issue: String,
        /// The name of the attachment, or its id
        name: String,
        #[command(flatten)]
        common: Common,
    },
    /// Delete the images that atldc attached and that no text shows
    DeleteUnusedImages {
        /// Issue key or URL
        issue: String,
        #[command(flatten)]
        common: Common,
    },
}

#[derive(Args)]
#[group(required = true, multiple = true)]
pub struct Entries {
    /// Give a field, by name or id, this value; without anything after the = the field gets empty
    #[arg(long, value_name = "FIELD=VALUE")]
    pub set: Vec<Entry>,
    /// Add a value to a field that can have several
    #[arg(long, value_name = "FIELD=VALUE")]
    pub add: Vec<Entry>,
    /// Remove a value from a field that can have several
    #[arg(long, value_name = "FIELD=VALUE")]
    pub remove: Vec<Entry>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Place {
    /// The issue that they go before
    #[arg(long, value_name = "ISSUE")]
    pub before: Option<String>,
    /// The issue that they go after
    #[arg(long, value_name = "ISSUE")]
    pub after: Option<String>,
}

#[derive(Args)]
pub struct Replace {
    #[command(flatten)]
    pub body: Body,
    /// The hash that read prints with the body that is to be replaced
    #[arg(long, value_name = "HASH")]
    pub body_hash: String,
    /// Replace the body although it has something that Markdown cannot hold
    #[arg(long)]
    pub allow_loss: bool,
}

#[derive(Subcommand)]
pub enum ChangePage {
    /// A new page
    Create {
        #[arg(long, value_name = "KEY")]
        space: String,
        #[arg(long, value_name = "TEXT")]
        title: String,
        /// Page id or URL of the parent
        #[arg(long, value_name = "PAGE")]
        parent: Option<String>,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        common: Common,
    },
    /// A new page with the body, the attachments and the labels of another one
    Copy {
        /// Page id or URL of the page to copy
        page: String,
        /// The title of the new page
        #[arg(long, value_name = "TEXT")]
        title: String,
        /// The space of the new page; if not given, that of its parent
        #[arg(long, value_name = "KEY")]
        space: Option<String>,
        /// Page id or URL of the parent; if not given, that of the copied page, but none in another space
        #[arg(long, value_name = "PAGE")]
        parent: Option<String>,
        /// Copy the page although the copy loses a restriction of who can view it
        #[arg(long)]
        allow_loss: bool,
        #[command(flatten)]
        common: Common,
    },
    /// A comment on a page
    Comment {
        /// Page id or URL
        page: String,
        /// The id of the comment on this page that the new one answers
        #[arg(long, value_name = "COMMENT", value_parser = id)]
        reply_to: Option<String>,
        #[command(flatten)]
        body: Body,
        #[command(flatten)]
        common: Common,
    },
    /// Replace the body of a page
    Update {
        /// Page id or URL
        page: String,
        #[command(flatten)]
        replace: Replace,
        /// What the change is about, for the history of the page
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        #[command(flatten)]
        common: Common,
    },
    /// Replace a comment
    UpdateComment {
        /// Page id or URL
        page: String,
        /// The id of the comment
        #[arg(value_parser = id)]
        comment: String,
        #[command(flatten)]
        replace: Replace,
        #[command(flatten)]
        common: Common,
    },
    /// Give a page the body of one of its old versions again
    Restore {
        /// Page id or URL
        page: String,
        /// The version whose body comes back; read page history lists them
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        version: u32,
        /// The hash that read prints with the present body
        #[arg(long, value_name = "HASH")]
        body_hash: String,
        /// What the change is about, for the history of the page
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        #[command(flatten)]
        common: Common,
    },
    /// Give a page another title
    Rename {
        /// Page id or URL
        page: String,
        #[arg(long, value_name = "TEXT")]
        title: String,
        #[command(flatten)]
        common: Common,
    },
    /// Move a page, with those below it, below another page of its space
    Move {
        /// Page id or URL
        page: String,
        /// Page id or URL of the new parent
        #[arg(long, value_name = "PAGE")]
        parent: String,
        /// Move the page although it loses a restriction of who can view it
        #[arg(long)]
        allow_loss: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Add labels to a page or remove them
    Label {
        /// Page id or URL
        page: String,
        #[command(flatten)]
        labels: Labels,
        #[command(flatten)]
        common: Common,
    },
    /// Attach files as they are
    Attach {
        /// Page id or URL
        page: String,
        /// The files
        #[arg(required = true)]
        file: Vec<PathBuf>,
        /// Give what the page has under the name of a file a new version
        #[arg(long)]
        new_version: bool,
        #[command(flatten)]
        common: Common,
    },
    /// Move a page to the trash of its space
    Delete {
        /// Page id or URL
        page: String,
        /// The hash that read prints with the body that is to be deleted
        #[arg(long, value_name = "HASH")]
        body_hash: String,
        #[command(flatten)]
        common: Common,
    },
    /// Delete a comment, for good
    DeleteComment {
        /// Page id or URL
        page: String,
        /// The id of the comment
        #[arg(value_parser = id)]
        comment: String,
        /// The hash that read prints with the body that is to be deleted
        #[arg(long, value_name = "HASH")]
        body_hash: String,
        #[command(flatten)]
        common: Common,
    },
    /// Move an attachment with all its versions to the trash of its space
    DeleteAttachment {
        /// Page id or URL
        page: String,
        /// The name of the attachment
        name: String,
        #[command(flatten)]
        common: Common,
    },
    /// Delete the images that atldc attached and that no text shows
    DeleteUnusedImages {
        /// Page id or URL
        page: String,
        #[command(flatten)]
        common: Common,
    },
}

#[derive(Args)]
#[group(required = true, multiple = true)]
pub struct Labels {
    /// Add this label, or several with a comma between them
    #[arg(long, value_name = "LABEL", value_delimiter = ',', value_parser = new_label)]
    pub add: Vec<String>,
    /// Remove this label, or several with a comma between them
    #[arg(long, value_name = "LABEL", value_delimiter = ',', value_parser = label)]
    pub remove: Vec<String>,
}

#[derive(Args)]
pub struct Common {
    /// The server to use; needed with several servers unless you pass a URL
    #[arg(long, value_name = "NAME")]
    server: Option<String>,
    /// Print JSON instead of text, always in full
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct Paged {
    /// Which part to print if it is long, 1 if not given; the output says how many there are
    #[arg(long, value_name = "N|all", conflicts_with = "json")]
    pub part: Option<Part>,
}

#[derive(Args)]
pub struct Cut {
    #[command(flatten)]
    pub parts: Paged,
    /// Write the whole body or description, in Markdown, to a new FILE instead of printing it, with its attached images beside it
    #[arg(long, value_name = "FILE.md", conflicts_with_all = ["json", "part"])]
    pub save: Option<PathBuf>,
}

#[derive(Args)]
pub struct Paging {
    /// Most results to return
    #[arg(long, value_name = "N", default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: u32,
}

#[derive(Args)]
pub struct Body {
    /// Read the body from FILE, or from stdin with -
    #[arg(long, value_name = "FILE")]
    pub body_file: PathBuf,
}

fn id(text: &str) -> Result<String, &'static str> {
    let is_id = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if is_id { Ok(text.to_owned()) } else { Err("give the id of a comment, which is a number") }
}

/// The label as Confluence stores it: it makes capitals small, and several labels of one with white space.
fn label(text: &str) -> Result<String, &'static str> {
    let label = text.trim();
    if label.is_empty() || label.contains(char::is_whitespace) {
        return Err("a label has no space in it; several need a comma between them");
    }
    Ok(label.to_lowercase())
}

/// As `label`, for one that a page is to get. Confluence 9.2 answers any other with a 500 that gives no reason. One to
/// remove is only compared with those that the page has.
fn new_label(text: &str) -> Result<String, &'static str> {
    let label = label(text)?;
    if label.starts_with('~') || label.contains(|c| ".:;!?&#*^@()[]<>".contains(c)) {
        return Err("a label cannot have one of . : ; ! ? & # * ^ @ ( ) [ ] < > in it or start with ~; \
                    - and _ are possible");
    }
    // The server counts as Java does, which takes most emoji for two characters.
    if label.encode_utf16().count() > 255 {
        return Err("a label has at most 255 characters");
    }
    Ok(label)
}

fn web_url(text: &str) -> Result<Url, &'static str> {
    let url = Url::parse(text).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
    url.ok_or("give the whole URL of a web page, with http:// or https://")
}

impl Cli {
    pub fn call(&self) -> Call {
        let (writes, (deletes, (product, target, common)), more) = match &self.grade {
            Grade::Read(read) => (false, (false, read.parts()), Vec::new()),
            Grade::Preview(change) => (false, (false, change.parts().1), change.more()),
            Grade::Write(change) => (true, change.parts(), change.more()),
        };
        let targets = target.into_iter().chain(more).cloned().collect();
        Call { product, targets, server: common.server.clone(), writes, deletes, json: common.json }
    }
}

type Parts<'a> = (Product, Option<&'a String>, &'a Common);

impl Read {
    fn parts(&self) -> Parts<'_> {
        match self {
            Read::Issue(
                ReadIssue::Show { issue, common, .. }
                | ReadIssue::Comment { issue, common, .. }
                | ReadIssue::Attachments { issue, common, .. }
                | ReadIssue::Attachment { issue, common, .. }
                | ReadIssue::History { issue, common, .. }
                | ReadIssue::Worklog { issue, common, .. },
            ) => (Product::Jira, Some(issue), common),
            Read::Issue(ReadIssue::Search { common, .. } | ReadIssue::Fields { common, .. }) => {
                (Product::Jira, None, common)
            }
            Read::Page(
                ReadPage::Show { page, common, .. }
                | ReadPage::History { page, common, .. }
                | ReadPage::Attachments { page, common, .. }
                | ReadPage::Attachment { page, common, .. }
                | ReadPage::Comments { page, common, .. }
                | ReadPage::Comment { page, common, .. },
            ) => (Product::Confluence, Some(page), common),
            Read::Page(ReadPage::Search { common, .. }) => (Product::Confluence, None, common),
        }
    }
}

impl Change {
    /// The issues or pages that the command names after its first one.
    fn more(&self) -> Vec<&String> {
        match self {
            Change::Issue(ChangeIssue::Transition { issue, .. } | ChangeIssue::Edit { issue, .. }) => {
                issue.iter().skip(1).collect()
            }
            Change::Issue(ChangeIssue::Link { other, .. } | ChangeIssue::Unlink { other, .. }) => vec![other],
            Change::Page(ChangePage::Move { parent, .. }) => vec![parent],
            Change::Page(ChangePage::Copy { parent, .. }) => parent.iter().collect(),
            Change::Issue(ChangeIssue::Rank { issue, place, .. }) => {
                issue.iter().skip(1).chain(&place.before).chain(&place.after).collect()
            }
            _ => Vec::new(),
        }
    }

    /// If the command deletes, and its parts.
    fn parts(&self) -> (bool, Parts<'_>) {
        match self {
            Change::Issue(ChangeIssue::Create { parent, common, .. }) => {
                (false, (Product::Jira, parent.as_ref(), common))
            }
            Change::Issue(
                ChangeIssue::Comment { issue, common, .. }
                | ChangeIssue::LogWork { issue, common, .. }
                | ChangeIssue::Update { issue, common, .. }
                | ChangeIssue::Attach { issue, common, .. }
                | ChangeIssue::Link { issue, common, .. }
                | ChangeIssue::Unlink { issue, common, .. }
                | ChangeIssue::LinkUrl { issue, common, .. }
                | ChangeIssue::UnlinkUrl { issue, common, .. }
                | ChangeIssue::UpdateComment { issue, common, .. },
            ) => (false, (Product::Jira, Some(issue), common)),
            Change::Issue(
                ChangeIssue::Transition { issue, common, .. }
                | ChangeIssue::Edit { issue, common, .. }
                | ChangeIssue::Rank { issue, common, .. },
            ) => (false, (Product::Jira, issue.first(), common)),
            Change::Issue(
                ChangeIssue::Delete { issue, common, .. }
                | ChangeIssue::DeleteComment { issue, common, .. }
                | ChangeIssue::DeleteAttachment { issue, common, .. }
                | ChangeIssue::DeleteUnusedImages { issue, common },
            ) => (true, (Product::Jira, Some(issue), common)),
            Change::Page(ChangePage::Create { parent, common, .. }) => {
                (false, (Product::Confluence, parent.as_ref(), common))
            }
            Change::Page(
                ChangePage::Copy { page, common, .. }
                | ChangePage::Comment { page, common, .. }
                | ChangePage::Update { page, common, .. }
                | ChangePage::Restore { page, common, .. }
                | ChangePage::Rename { page, common, .. }
                | ChangePage::Move { page, common, .. }
                | ChangePage::Label { page, common, .. }
                | ChangePage::Attach { page, common, .. }
                | ChangePage::UpdateComment { page, common, .. },
            ) => (false, (Product::Confluence, Some(page), common)),
            Change::Page(
                ChangePage::Delete { page, common, .. }
                | ChangePage::DeleteComment { page, common, .. }
                | ChangePage::DeleteAttachment { page, common, .. }
                | ChangePage::DeleteUnusedImages { page, common },
            ) => (true, (Product::Confluence, Some(page), common)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn leaves(command: &clap::Command, path: &str, out: &mut Vec<(String, clap::Command)>) {
        if !command.has_subcommands() {
            out.push((path.to_owned(), command.clone()));
        }
        for sub in command.get_subcommands() {
            leaves(sub, &format!("{path} {}", sub.get_name()), out);
        }
    }

    #[test]
    fn help_lists_every_command_with_its_options() {
        let mut all = Vec::new();
        leaves(&Cli::command(), "atldc", &mut all);
        assert_eq!(all.len(), 77);
        for (path, command) in all {
            let shown = path
                .replace("atldc preview ", "atldc <preview|write> ")
                .replace("atldc write ", "atldc <preview|write> ");
            let line = HELP.lines().find(|line| line.trim_start().starts_with(&format!("{shown} ")));
            let line = line.unwrap_or_else(|| panic!("{path} is not in the help"));
            for arg in command.get_arguments() {
                let name = match arg.get_long() {
                    None => format!("<{}>", arg.get_value_names().expect("name")[0]),
                    Some("json") => "--json ".to_owned(),
                    Some(flag) if !arg.get_action().takes_values() => format!("[--{flag}]"),
                    Some(option) => format!("--{option} "),
                };
                let common = ["--server ", "--json ", "--limit ", "--part ", "--save "].contains(&name.as_str());
                assert!(
                    if common { HELP.contains(&format!("  {name}")) } else { line.contains(&name) },
                    "{path}: {name}"
                );
            }
        }
    }

    #[test]
    fn clap_accepts_the_definition() {
        Cli::command().debug_assert();
    }
}
