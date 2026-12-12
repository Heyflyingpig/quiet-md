//! `quiet help` and `quiet help COMMAND`: the overview, and each command
//! with its options and an example, so an agent need not read the whole
//! guide (`quiet guide`) to call one.

use crate::fail::{R, fail};

pub const HELP: &str = "quiet — read, search, edit and script a Quiet library

  quiet ls [FOLDER] [-r] [--kind doc|md|board|table|folder] [--sort path|place|modified|created|title]
  quiet find WORDS… [--in FOLDER] [--limit N]
  quiet outline DOC                      headings with refs and sizes
  quiet read DOC[#REF] [--section] [--as md|text|xml|json] [--max-chars N]
  quiet blocks DOC[#REF] [--kind K] [--grep TEXT] [--done|--undone]
  quiet links DOC                        mentions out of and into DOC
  quiet path DOC|FOLDER [--relative]     where it is on disk (Quiet's 复制路径)
  quiet check [--fix]                   broken links, unreadable files, unused assets and table sources

  quiet new TITLE [--in FOLDER | --child-of DOC] [--md TEXT|-] [--kind doc|md|board|table] [--open]
  quiet new [TITLE] --template NAME [--in FOLDER]   从模板新建 ({{date}} {{title}}… filled)
  quiet templates [--in FOLDER]          the templates; `quiet template save ITEM` makes one
  quiet mkdir NAME [--in FOLDER]
  quiet insert DOC [--after|--before|--into|--end-of REF | --start | --end] --md TEXT|-
  quiet insert DOC --datatable PATH|ID [--table T] [--view V] [--after REF]
  quiet replace DOC#REF [--section] --md TEXT|-
  quiet delete DOC#REF [--section]
  quiet move DOC#REF --after|--before|--into REF [--section]
  quiet set DOC#REF [--text TEXT] [--done|--undone] [--kind K] [--seq-auto|--no-seq-auto] [--align A] [--bg C] [--color C] [--highlight C] [--wrap|--nowrap COLS]
  quiet replace-text DOC FIND WITH [--regex]   查找和替换 › 全部替换
  quiet tidy-spacing DOC                 整理本文空格
  quiet comments [DOC] [--in FOLDER] [--status open|solved|all]   评论: a page's, or every page's
  quiet comment DOC#REF TEXT [--quote PHRASE] | quiet comment DOC --page TEXT   a new one
  quiet comment reply|edit|react|solve|reopen|delete DOC ID …   answer, react, settle or remove one
  quiet rename ITEM TITLE | quiet rm ITEM…   ITEM: a document, or a folder (FOLDER/)
  quiet mv ITEM… FOLDER | quiet mv ITEM --before|--after ITEM | --start | --end [--in FOLDER]
  quiet duplicate ITEM [TITLE]           a copy beside it (\"TITLE 副本\")
  quiet pin|unpin ITEM…                  the sidebar's 置顶 list
  quiet info ITEM                        文档信息: where, times, 字数, size
  quiet props DOC [--icon E] [--cover FILE] [--width W] [--reading on|off] [--refs on|off] …
  quiet convert DOC --to md|doc [--force]   转换为 Markdown / Quiet 文档
  quiet export DOC --to FILE.md|FILE.svg [--all] [--force]   下载为

  quiet table DOC[#REF] [--view V] [--where 'F OP V']…   a 数据库's rows, filtered
  quiet table add|update|delete|import …  rows;  table field|view|new|rename|remove … its shape
  quiet board DOC[#REF]                  a 画板's elements; board add|rm|set|align|group|… 
  quiet history DOC [VERSION]            saved versions, or what changed since one
  quiet history save|label|delete|copy DOC …   版本历史's buttons
  quiet restore DOC VERSION              put a document back as it was
  quiet restore PATH --at TIME [--exact] a synced file or folder as it was then (removed files too)
  quiet log [PATH] [--by WHO] [--since T] a synced folder's changes: who (which agent), which device, what
  quiet show CHANGE [PATH]               one change, block by block
  quiet diff [PATH] [FROM [TO]]          what differs, block by block, from a change or time to another or to now
  quiet blame DOC                        who last changed each block, from which device, when
  quiet revert CHANGE | --batch ID       undo a change, or an agent's whole round, as a new change
  quiet trash [purge NAME…|empty] | quiet untrash NAME…   the trash
  quiet import PATH… [--in FOLDER]       files, a folder of notes, 思源笔记
  quiet settings [--trash-days N] [--history-limit N]   a top-level folder's settings
  quiet assets [clean [NAME…]]           pictures and files no document uses

  quiet folders [add PATH | remove NAME | rename NAME NEW | order NAME…]   the sidebar's top-level folders
  quiet open DOC[#REF] | --folder F | --trash   show it in Quiet, at that block
  quiet sync login [--email]|logout|status|check|devices|on F|off F|now [F]|mirror [URL]|list-remote|clone LIB DEST|history DOC|restore DOC V|export DEST
  quiet sync deploy|connect LINK|recover ADDR|server [official|ADDR]|pair|rotate-key|upgrade-server
                                         Quiet's cloud sync (`quiet help sync`)

  quiet run [FILE|-] [-e CODE]           a JavaScript script, as one transaction
  quiet call OP [JSON]                   any operation by name (what run's lib calls)
  quiet batch [JSON|-]                   several operations as one commit
  quiet mcp                              serve these as MCP tools on stdio
  quiet mcp --app [--web DIR]            the same, and Quiet itself in an agent's side panel
  quiet guide                            the full guide for agents (script API included)
  quiet guide import [--in FOLDER] [--lang zh|en]   the 开始指南 as a new folder
  quiet help COMMAND                     one command in detail
  quiet telemetry [on|off|status]        the anonymous daily usage counts

Writes take --dry-run (show the diff, write nothing) and --expect-rev REV.
Paths start with a top-level folder: the first part is one of the folders Quiet
has open on this computer (`quiet ls` lists them), e.g. Quiet Notes/工作/周报.
DOC is such a path (extension optional), a path or title only one document
has, or an id. REF is what outline/blocks print (#3~k7f2: position and
fingerprint), a position (#2.1) or a heading's text. New things go to the
--in folder, else the first folder. Global: --library DIR (that folder on its
own, paths starting in it), --json (or --format json): output and errors as
JSON. Exit codes: 0 done; 2 usage, bad_args; 3 not_found, ambiguous, stale_ref;
4 stale_rev, conflict; 1 the rest (io, confirm, exists, bad_kind…).

quiet ships inside Quiet (https://quiet.md). On macOS, Settings › 连接
Agent › 安装命令行工具 links it into ~/.local/bin (or link
/Applications/Quiet.app/Contents/MacOS/quiet there yourself); brew install
--cask quiet-md and the Windows installer put it on the PATH; on Linux it is bin/quiet
in the .tar.gz, and the AppImage runs it when called as quiet. The agent
skill: npx skills add s1dashu/quiet-md.";

/// (names, usage and notes).
const COMMANDS: &[(&[&str], &str)] = &[
    (&["ls"], "quiet ls [FOLDER] [-r] [--kind doc|md|board|table|folder] [--sort path|place|modified|created|title]

Lists a folder; with none, the top-level folders: those Quiet has open, where each
is on disk and whether it opens (two of one name: use its key, which --json
shows, as the first part of a path). -r goes into subfolders. Each line:
path, [kind], last modified. --sort place: the sidebar's order (as dragged);
modified and created: newest first; the default is by path.

  quiet ls 工作 -r --kind doc"),
    (&["find", "search"], "quiet find WORDS… [--in FOLDER] [--limit N]

Documents holding every word (any case) in their title or text, best first,
each with up to 5 matching blocks and their refs. Default limit 20.

  quiet find 季度 预算 --in 工作"),
    (&["outline"], "quiet outline DOC

The document's rev, size and headings, each with its ref, level, seq_auto
(whether it numbers itself) and section size; a document without headings
lists its top-level blocks instead. Read this before reading or editing a
long document.

  quiet outline 周报"),
    (&["read", "cat"], "quiet read DOC[#REF] [--section|--no-heading] [--as md|text|xml|json] [--max-chars N]

The document (or the block REF; --section: the heading and its section;
--no-heading: the section without its heading) as
Markdown, plain text, DocxXML or JSON blocks. Prints at most 40000
characters unless --max-chars says otherwise (0: everything). Text and JSON
blocks show a 数据库 block's current path from its top-level folder.

  quiet read 周报#'本周进展' --section"),
    (&["blocks"], "quiet blocks DOC[#REF] [--kind K] [--grep TEXT] [--done|--undone]

Blocks with ref, kind and text, filtered: --kind text|h1…h9|heading|bullet|
ordered|todo|code|quote|callout|table|image|board|datatable…, --grep (any
case), --done / --undone for todos. With #REF, only that block and its children.
A heading also carries level and seq_auto (whether it numbers itself).

  quiet blocks 发布计划 --kind todo --undone"),
    (&["links"], "quiet links DOC

@mentions of other documents in DOC (broken ones marked) and the documents
that mention DOC."),
    (&["path"], "quiet path DOC|FOLDER [--relative]

Where a document or folder is on disk: the file itself (.xml, .md, a 画板's
.excalidraw, a 数据库's .sqlite; a folder with a 正文: that document's file), or the
folder. --relative: its path from its top-level folder. What Quiet's
复制路径 and 复制相对路径 copy, and every command takes either back as DOC.

  quiet path 周报
  quiet read '/Users/me/Documents/Quiet Notes/工作/周报.xml'"),
    (&["check"], "quiet check [--fix] [--dry-run]

The whole library: unreadable files, broken mentions, empty documents, unused
assets, and missing, trashed or stale 数据库 sources. --fix saves current fallback paths
and adds ids to older path-only references to standalone tables. Missing
sources need a source to become available. --fix --dry-run previews saves."),
    (&["new"], "quiet new TITLE [--in FOLDER | --child-of DOC] [--md TEXT|-] [--kind doc|md|board|table] [--fields A,B,… | --csv TEXT|-] [--open]

--open shows it in Quiet once written, as 新建 there does (`quiet open`).
--child-of: 新建子文档, a page under DOC (a Quiet document), which becomes a
folder holding it, with DOC as the folder's 正文.

A new document (DocxXML; --kind md or --markdown for a .md file), its body
from Markdown; an empty board; or a 数据库 with the columns --fields names,
or from CSV text whose first row names them (types guessed from the values).

  quiet new 会议纪要 --in 会议 --md '# 议题\\n- [ ] 预算'
  quiet new 书单 --kind table --fields 书名,作者,状态
  quiet new 架构图 --kind board

quiet new [TITLE] --template NAME [--in FOLDER]: 从模板新建, a copy of template
NAME (`quiet templates`) with {{date}} {{time}} {{weekday}} {{title}}
({{date:YYYY/MM/DD}}, {{time:HH:mm}}; 日期 时间 星期 标题 too) filled in; a
folder template comes with everything in it. TITLE renames the copy.

  quiet new --template 周报 --in 工作"),
    (&["templates"], "quiet templates [--in FOLDER]

The templates of FOLDER's top-level folder (else of each): what is in its
模板 / Templates folder at the top, documents, Markdown, boards, 数据库 or whole
folders. `quiet new --template NAME` makes a page from one."),
    (&["template"], "quiet template save ITEM

存为模板: a copy of ITEM (a document or a folder) in its top-level folder's
模板 folder (made if missing; Templates in English), for 新建 › 从模板新建."),
    (&["mkdir"], "quiet mkdir NAME [--in FOLDER]"),
    (&["insert", "add"], "quiet insert DOC [--after|--before|--into|--end-of REF | --start | --end] --md TEXT|-
quiet insert DOC --datatable PATH|ID [--table T] [--view V] [--after REF]

New blocks from Markdown or a reference to an existing Quiet 数据库.
--datatable takes the table document's path or id in the same top-level
folder. Use a DocxXML target. Defaults to the first table and its first view.
Inserts at the end by default. DOC#REF alone means
--after REF. --into puts them inside REF (a list item, quote, callout,
column) after its last child; --end-of at the end of heading REF's section.
A document that is one empty line is replaced. [[path or title]] mentions
another document: in its own top-level folder first, then in the others (several
there: ambiguous; write [[id]]).

  quiet insert 周报 --after '#3~k7f2' --md '- [ ] 补测试'
  quiet insert 方案 --end-of 风险 --md '- 许可证需要审核，见 [[法务/清单]]'
  quiet insert 周报 --datatable 工作/任务.sqlite --table 任务 --view 本周 --after '#3'"),
    (&["replace"], "quiet replace DOC#REF [--section] --md TEXT|-

The block (--section: the heading and its section) replaced by the Markdown."),
    (&["delete"], "quiet delete DOC#REF [--section]"),
    (&["move"], "quiet move DOC#REF --after|--before|--into|--end-of REF | --start | --end [--section]

  quiet move 方案#'风险' --section --after '#2~m4qa'"),
    (&["set"], "quiet set DOC#REF [--text TEXT] [--done|--undone] [--kind text|h1…h9|bullet|ordered|todo|quote|code]
      [--seq-auto|--no-seq-auto] [--align left|center|right] [--bg COLOR] [--color COLOR] [--highlight COLOR]
      [--wrap COLS] [--nowrap COLS]

Changes one block in place: its text (inline Markdown), a todo's state, its
kind, or that a heading numbers itself (--seq-auto, as typing \"1. \" on it
does in the app; --no-seq-auto turns it off; only headings take it); and as
the block menu's 对齐 and 颜色 do, its alignment, its fill (--bg: light-gray …
light-purple, medium-gray, gray, red, orange, yellow, green, blue, purple),
its text's color (--color: gray red orange yellow green blue purple) and
highlight (--highlight, the --bg colors). none clears one. A Markdown page
keeps no numbering, colors or alignment (bad_kind). On a table, --nowrap turns
自动换行 off for columns COLS (numbers from 1: 2,3; or all): their text keeps to
one line, cut with an ellipsis; --wrap turns it back on. Markdown pages keep it.

  quiet set 发布计划#'#7~p2ka' --done
  quiet set 周报#'本周进展' --seq-auto
  quiet set 周报#风险 --bg light-red --color red
  quiet set 周报#b12 --nowrap 2,3"),
    (&["replace-text", "substitute"], "quiet replace-text DOC FIND WITH [--regex]

查找和替换 › 全部替换: every hit of FIND in the title and text (any case, as the
find box), replaced, as one change; inline objects are left alone. --regex:
FIND is a regular expression and WITH may use $1, ${name}.

  quiet replace-text 周报 v1.2 v1.3
  quiet replace-text 周报 '(\\d+)月' '$1 月' --regex"),
    (&["comments"], "quiet comments [DOC] [--in FOLDER] [--status open|solved|all] [--all] [--solved]

评论: a page's threads, or (no DOC) those of every page in FOLDER and its
folders, the whole library without one; the open ones unless --status says
otherwise. Each has its id, status, what it is on (anchor: text, block, page,
or deleted when its words are gone — 原文已删除), the words (quote), the blocks
(refs) and every reply. --json for all of it.

  quiet comments 周报
  quiet comments --in 项目 --status all --json"),
    (&["comment"], "quiet comment DOC#REF TEXT [--quote PHRASE [--occurrence N]] [--author NAME]
quiet comment DOC --page TEXT
quiet comment reply DOC ID TEXT | edit DOC ID --reply RID TEXT
quiet comment react DOC ID EMOJI [--reply RID]
quiet comment solve|reopen DOC ID | delete DOC ID [--reply RID]

A new 评论 on a block: on PHRASE in its words (the Nth time it is there), on
all of them, or on the block itself when it has none (an image, a code block, a
画板); --page: on the whole page (全文评论). TEXT may use Markdown inline
(links, **bold**). The author is --author, else $QUIET_AUTHOR, else your
account's name: an agent writes its own name. `reply` answers a thread,
`edit` changes a reply, `react` gives an emoji on a reply (the first without
--reply; again takes it back), `solve` and `reopen` settle it or open it again,
`delete` removes a reply (the first: the whole thread) or the thread.

  quiet comment 周报#风险 '这里需要数据支持' --quote 进度落后
  quiet comment reply 周报 c3k9x2m1q8z0a '已补充' --author Claude
  quiet comment react 周报 c3k9x2m1q8z0a 👍
  quiet comment solve 周报 c3k9x2m1q8z0a"),
    (&["tidy-spacing", "spacing"], "quiet tidy-spacing DOC

整理本文空格: a space between Chinese and Latin letters or digits, everywhere
in the document (title, tables, folded text; not code), as the app's menu does."),
    (&["rename"], "quiet rename ITEM TITLE

A document or a folder (FOLDER/: a trailing slash says it is the folder). The
file follows the title. Mentions in other documents keep working. A top-level
folder is renamed with `quiet folders rename`."),
    (&["mv"], "quiet mv ITEM… FOLDER
quiet mv ITEM --before ITEM | --after ITEM | --start | --end [--in FOLDER]

Into FOLDER (a full path; a top-level folder's name alone: its top), as a
drag in the sidebar: documents and folders (FOLDER/), several at once in one
commit. Into another top-level folder the files go over and mentions of them
keep working. With a place, ITEM goes among its siblings in the sidebar's
order (`ls --sort place`): before or after one, first, last; --in moves it
there first.

  quiet mv 工作/周报 工作/旧 工作/草稿/ 归档
  quiet mv 工作/周报 --before 工作/月报"),
    (&["rm"], "quiet rm ITEM…

To the trash (a folder with what it holds), kept there as long as `quiet
settings` says (30 days unless changed); `quiet untrash` brings it back."),
    (&["table"], "quiet table DOC[#REF] [--table T] [--view V] [--where 'FIELD OP VALUE']… [--any]
      [--sort FIELD[:desc]]… [--group FIELD]… [--fields A,B] [--limit N] [--offset N]
      [--stats [sum,average…]] [--as json|csv|md]
quiet table add DOC[#REF] --set Field=Value … | --rows JSON|-
quiet table update DOC[#REF] ROW --set Field=Value … | --rows JSON|-
quiet table update DOC --where COND… --set Field=Value …
quiet table delete DOC[#REF] ROW… | --where COND…
quiet table duplicate DOC[#REF] ROW… | --where COND…     each copy right below its row
quiet table move DOC[#REF] ROW… --before ROW | --after ROW | --to N|start|end
quiet table import DOC (--csv FILE|- | --rows JSON|-) [--create-fields]
quiet table field add DOC NAME --type T [--options A,B] [--formula EXPR] [--link TABLE [--two-way] [--single]]
      [--lookup LINKFIELD.FIELD [--rollup R]] [--format F] [--after FIELD]
quiet table field change DOC NAME [--name NEW] [--type T] [--options A,B] [--add-option X] [--remove-option X]
      [--rename-option OLD=NEW] [--formula EXPR] [--link TABLE] [--lookup L.F] [--format F]
quiet table field rename DOC NAME NEW  |  quiet table field delete DOC NAME…
quiet table field duplicate DOC NAME   复制字段: \"NAME 副本\" after it, its cells copied
quiet table view DOC                   the views and their settings
quiet table view add DOC NAME [--kind grid|kanban|calendar|gantt|form]
quiet table view set DOC NAME [--where COND]… [--any] [--sort F[:desc]]… [--group F]… [--hide A,B]
      [--show A,B] [--nowrap A,B] [--wrap A,B] [--order A,B…] [--stack F] [--date F] [--end F] [--stats F=sum,…] [--clear filter|sort|group|stats|hidden]
quiet table view rename DOC NAME NEW  |  quiet table view delete DOC NAME
quiet table new DOC NAME [--fields A,B | --csv FILE|-]   another table in the file
quiet table rename DOC NAME NEW  |  quiet table remove DOC NAME [--force]

A 数据库 file, or the 数据库 block REF in a document; --table picks one of
its tables (the first by default). Rows have ids that last (r12).

Reading: every row in the table's order, or with --view a view's 筛选, 排序,
分组 and hidden fields; --where / --sort / --group add to the view (their
sorts and groups come first). OP: = != ~ (contains) !~ > >= < <= empty
notempty before after, or 等于 不等于 包含 不包含 为空 不为空 早于 晚于; only those
the field's type takes (the error lists them). Conditions hold together;
--any: any of the given ones. A date compares with a day (2026-11-26) or one
relative to today: today, yesterday, tomorrow, this_week, last_week,
next_week, this_month, last_month, next_month, past_7, next_7, past_30,
next_30, or any number: past_14 (今天, 本周, 过去 7 天内 …). Grouped output comes in sections (JSON:
groups with field, value, count, rows). --stats gives each column's 统计
(numbers sum/average/min/max, dates earliest/latest, checkboxes
checked/unchecked, the rest filled/unique, or the view's own), or the ones
named. --as csv|md prints the shown rows and fields as CSV or a Markdown
table. The output lists the file's tables and views, and each field's type,
options, formula, link or lookup.

Writing: values are text as the app shows them, written as if pasted:
numbers, dates, checkboxes (true/false), select options (new ones are
added), several joined with commas; a link (关联) takes the other table's
rows by their first field's text, or by id (r12). Computed fields
(formula, lookup, auto_number, created/modified time) cannot be written.
--rows takes [{\"Field\": value}]; for update each needs \"_id\". import
adds rows by column name: a column no field has is an error unless
--create-fields (its type guessed from the values).

Fields: types by key or the app's name (single_select or 单选, link or 关联…):
text single_select multi_select person date attachment number checkbox url
formula lookup auto_number phone email location barcode progress currency
rating link created_time modified_time. A formula is checked before it is
saved (bad_formula, with where). A type change converts the cells and says
how many could not be. --format: plain, thousands, percent, a digit
(decimals), currency=$, stars=N, prefix=X, time, a date format (dash, cn…).
The first field cannot be deleted; the last view and the last table cannot
be removed; a table other tables link to needs --force (those links turn to
text). A view's --nowrap fields keep their text to one line, cut with an
ellipsis, in any row height (自动换行 off; --wrap turns it back on). The subcommand words come first: a document called view, new, field…
is named by its file name (view.sqlite) or path.

  quiet table 书单 --view 在读 --where '评分 >= 9' --sort 评分:desc
  quiet table 书单 --where '读完 = this_month' --stats --as md
  quiet table update 书单 --where '状态 = 想读' --set 状态=在读
  quiet table field add 书单 作家 --type link --link 作者 --two-way
  quiet table view set 书单 看板 --group 状态 --hide 备注
  quiet table view set 书单 表格 --nowrap 简介"),
    (&["board"], "quiet board DOC[#REF] [--full]
quiet board add DOC[#REF] --elements JSON|- [--replace]
quiet board rm DOC[#REF] ID…
quiet board set DOC ID… [--x N] [--y N] [--stroke #hex] [--fill #hex|none] [--opacity 0-100] [--link URL|none]
quiet board duplicate|front|back|forward|backward|group|ungroup|lock|unlock DOC ID…
quiet board align DOC left|right|top|bottom|center|middle ID…
quiet board distribute DOC x|y ID…  |  quiet board flip DOC x|y ID…

A 画板 file, or the board block REF in a document. `board` lists elements
(id, type, position, size, text or label, arrow ends) and their bounds;
--full adds the scene as Excalidraw JSON. `board add` takes Excalidraw
element skeletons, as convertToExcalidrawElements does: type (rectangle,
ellipse, diamond, text, arrow, line, frame), x, y, optional width, height,
label: {text}, text (for text), strokeColor, backgroundColor, id (to point
arrows at), start/end: {id} for arrows. New elements go on top; --replace
clears the board first. The rest are the selection's menu: set moves
elements (their labels with them) and colors them; duplicate (the copy
offset, as ⌘D), the layer order, 组合 (an element in a group brings its
group, as a click does), 对齐 (2 or more), 分布 (3 or more), 翻转, 锁定.

  quiet board add 架构图 --elements '[{\"type\":\"rectangle\",\"id\":\"a\",\"x\":0,\"y\":0,\"label\":{\"text\":\"App\"}},{\"type\":\"rectangle\",\"id\":\"b\",\"x\":300,\"y\":0,\"label\":{\"text\":\"CLI\"}},{\"type\":\"arrow\",\"x\":100,\"y\":35,\"start\":{\"id\":\"a\"},\"end\":{\"id\":\"b\"}}]'"),
    (&["history"], "quiet history DOC [VERSION]
quiet history save DOC [--label NAME]
quiet history label DOC VERSION [NAME]
quiet history delete DOC VERSION…
quiet history copy DOC VERSION [TITLE]

The versions kept of DOC, newest first (each save keeps the text it
replaced). With VERSION (its name, or 1 for the newest, 2 …): what changed
from it to now. The rest are 版本历史's buttons: save (保存当前版本, named
or not), label (重命名; no NAME clears it), delete, copy (另存为副本: a new
document from that version, \"<title>（<name or time>）\" by default)."),
    (&["restore"], "quiet restore DOC VERSION
quiet restore PATH --at TIME [--exact] [--all] [--dry-run]

DOC put back as it was at VERSION. What it has now is kept as a version
first, so a restore can itself be undone.
--at: a file or folder of a synced folder (FOLDER/path, or a path on disk;
FOLDER alone for all of it) as the cloud's history had it at TIME (see
`quiet help log`), files removed since put back too; files made since stay
unless --exact. The restoring goes up as a new change, so it can be undone
the same way. Quiet's own files (.quiet/) stay as they are unless --all.

  quiet restore Notes/周报 --at yesterday
  quiet restore Notes --at \"2026-12-08 15:00\" --dry-run"),
    (&["log"], "quiet log [PATH] [--in FOLDER] [--by WHO] [--since TIME] [--limit N] [--all] [--json]

A synced folder's changes, newest first, from the cloud's history: each with
its id, time, who made it (the agent, from the CLI or MCP; your own edits
just name the device) and from which device, and the files it touched. PATH
(FOLDER/path, a path on disk, or FOLDER) keeps the changes that touched it,
a file removed since included; without it, --in FOLDER or the only synced
folder. --by keeps those whose writer or device has WHO in it. Quiet's own
files (.quiet/) are left out unless --all.
TIME: 2h, 3d, 1w (ago), yesterday, 15:00 (today), 2026-12-08 15:00.
A CHANGE (show, diff, restore --at): an id or its start, @0 the newest, @1
the one before …, or a TIME (the last change by then).

  quiet log Notes/周报 --by claude
  quiet show @0"),
    (&["show"], "quiet show CHANGE [PATH] [--in FOLDER] [--all] [--json]

What one change (see `quiet help log`) did: for each file, a page's blocks
added (+), removed (-) and changed (~, before → after); other text by line;
anything else by size. PATH keeps one file or folder."),
    (&["blame"], "quiet blame DOC [--limit N] [--json]

Each block of a synced page (DocxXML or Markdown) with the change it last
changed in: its id, when, who (the agent, or the device for your own edits).
Blocks changed on disk and not synced yet say so. It looks back over the
newest N versions (60); a block the same in all of them names the oldest.

  quiet blame Notes/周报"),
    (&["revert"], "quiet revert CHANGE [PATH] [--take PATH]… [--dry-run] [--json]
quiet revert --batch ID [PATH] [--take PATH]… [--dry-run]

Undo a change (see `quiet help log`), or with --batch every change one
round of an agent made (a CLI, MCP or script process is one round, or what
QUIET_BATCH named; `quiet log --json` shows each change's batches), as a new
change, which can itself be undone. PATH keeps one file or folder. A file
changed since is merged block by block where it is a DocxXML page (the
round's blocks undone, later edits kept); where that can't be done it is
left as it is and listed, unless --take names it (then the later changes to
it are undone too; they stay in the history).

  quiet revert --batch 3f9a1c2b7d0e --dry-run
  quiet revert @0"),
    (&["diff"], "quiet diff [PATH] [FROM [TO]] [--in FOLDER] [--all] [--json]

What differs in a synced folder or one of its files, from FROM (a change or
time, see `quiet help log`; the last change without it) to TO (another; the
files as they are now without it), as `quiet show` shows it.

  quiet diff Notes/周报 yesterday
  quiet diff Notes @3 @0"),
    (&["trash"], "quiet trash [--in FOLDER]
quiet trash purge NAME… --force  |  quiet trash empty --force

What is in the trash (kept 30 days unless `quiet settings` says otherwise),
with ids for `quiet untrash`. Each top-level folder has its own; untrash puts
a document back where it was. purge (彻底删除) and empty (清空回收站) delete
for good: they need --force (else error confirm), or --dry-run to see what
would go."),
    (&["untrash"], "quiet untrash NAME…

Brings the documents and folders called NAME (or with that id) back from the trash, to where they were."),
    (&["import"], "quiet import PATH… [--in FOLDER]

Copies into the library, the originals left alone: a file — Markdown (.md,
.txt; pictures beside it are copied in), DocxXML (.xml), CSV/TSV (as a
数据库), .excalidraw (as a 画板); a folder of notes (Obsidian, Typora, any
Markdown) as a folder, its sub-folders, front matter and file times kept,
![[embeds]] found as Obsidian finds them, hidden folders and node_modules
skipped; or 思源笔记 (a workspace, its data folder, a notebook, a .sy.zip),
several notebooks inside one folder, each database a 数据表 (related ones in
one file), with a report of what changed form (siyuan in the JSON: degraded,
block_refs, broken_refs, tables, table_losses, databases …)."),
    (&["settings"], "quiet settings [--in FOLDER] [--trash-days N] [--history-limit N] [--set KEY=VALUE]…

设置 › 文档库 for each top-level folder (or the one --in names): how many days
the trash keeps things (1–30), how many versions each document keeps (1–30).
Also shows where 快速笔记 go (the app's preference; set it in the app), and
设置 › 编辑, which --set changes (the app takes it when it next comes forward):
  backspace_to_title, cjk_spacing, markdown_shortcuts, auto_pair,
  smart_punctuation, calculate, vim, vim_switch_input, code_wrap,
  typewriter, smooth_caret, paragraph_focus, page_numbers, spell_check,
  grammar_check   on | off
  insert_menu list | tiles          quick_new last | document | markdown
  code_indent 4 | 2 | tab           paste formatting | text
  image_width original | 25 | 50 | 75 | 100
  image_align center | left         comments_pane always | when_needed
and 设置 › 网络与隐私 › 发送崩溃报告 (Send crash reports): crash_reports on | off
e.g. quiet settings --set code_wrap=on --set code_indent=2"),
    (&["assets"], "quiet assets | quiet assets clean [NAME…]

清理未使用的图片和附件: the files in .assets no document uses, with sizes;
clean moves them (or the ones named) out, as the app does."),
    (&["info"], "quiet info ITEM

文档信息: path, id, kind, top-level folder, created and modified, pinned, the
file on disk; created as the row under the app's title says it (a date in the
front matter, created or date, first); for a document 字数 and 字符数 (as the app counts), bytes, versions
kept and rev; for a folder how many documents and folders it holds."),
    (&["props"], "quiet props DOC [--icon EMOJI|none] [--cover FILE|none] [--cover-x N] [--cover-y N]
      [--width standard|wide|full] [--reading on|off] [--refs on|off] [--outline on|off]
      [--info-row off|created,modified]
      [--set KEY=VALUE]… [--type KEY=text|list|number|checkbox|date|datetime]…
      [--add KEY=ITEM]… [--remove KEY=ITEM]… [--rename OLD=NEW]… [--unset KEY]…
      [--yaml TEXT]

A document's own settings, shown, or set: 文档图标, 封面 (a picture copied
in; -1…1 places it), 页宽, 阅读模式, 显示引用列表, the pinned 目录, the
文档信息 row under the title. Icon and cover are a Quiet document's.

属性 (a Markdown file's front matter, a Quiet document's <properties>), as
the panel under the title edits them: --set gives a value (in the type the
property has; a new one's from what it looks like: 5, 2026-12-05, true…;
tags and aliases take items split at commas); --type changes a type,
keeping what fits; --add and --remove change a list's items; --rename and
--unset; --yaml replaces them all with that YAML. Each flag repeats; only
the lines of what changed are rewritten in the file.

  quiet props 周报 --icon 📝 --width wide
  quiet props 三体 --set 状态=在读 --add tags=科幻,小说 --type 评分=number"),
    (&["convert"], "quiet convert DOC --to md|doc [--force]

转换为 Markdown / 转换为 Quiet 文档: the file changes format (its text before is
kept as a version). What the other format cannot hold (colors, columns,
icon and cover…; front matter the other way) is listed in error confirm;
--force goes ahead."),
    (&["export"], "quiet export DOC --to FILE.md [--all] [--force]
quiet export BOARD --to FILE.svg|FILE.excalidraw
quiet export --git DEST [--in FOLDER]

下载为 → Markdown: 仅文本, or with --all 所有内容 (pictures, files and each
画板's SVG and .excalidraw in FILE.assets/ beside it). A 画板 exports as SVG or
Excalidraw. An existing file needs --force. PDF and printing need the app; a
数据库 exports with `quiet table DOC --as csv`.

--git: the folder and its whole history as a Git repository in DEST (new or
empty; several folders: one each in DEST/<name>), one commit per version, by
who wrote it, from which device, at its time: the cloud's history, so the
folder must sync (`quiet sync on`). Versions whose
contents are gone (older history thinned) are left out. Run again on the same
DEST: what is new is added, and files you changed there are left as they are."),
    (&["batch"], "quiet batch [JSON|-]

A JSON list of operations, [{\"op\": NAME, \"args\": {…}}, …] (the names
`quiet call` takes), from the argument or stdin, run in order as one
commit: if one fails, nothing is written. The output has each one's result
under results, and what was written under changes.

  echo '[{\"op\":\"mkdir\",\"args\":{\"name\":\"归档\"}},{\"op\":\"mv\",\"args\":{\"doc\":\"周报\",\"folder\":\"归档\"}}]' | quiet batch"),
    (&["run"], "quiet run [FILE|-] [-e CODE] [--timeout SECS] [--dry-run]

A JavaScript script against `lib` (see `quiet guide`, \"Script API\"). The
whole script is one transaction: if it throws or times out (60 s), nothing
is written. Top-level await and return work; a returned value is printed.

  quiet run -e 'return lib.find(\"预算\").results.map(r => r.path)'"),
    (&["call"], "quiet call OP [JSON|-]

Any operation by its name with JSON arguments, as `lib.call` in a script.
Operations: ls find load outline read blocks links check history trash_list
info props settings assets (reading; props and settings also write);
insert replace remove move set create mkdir rename mv trash pin unpin
duplicate restore untrash import convert replace_text tidy_spacing
comments comment_add comment_reply comment_edit comment_react comment_solve
comment_reopen comment_delete
trash_purge version_save version_label version_delete version_copy
assets_clean table table_add table_update table_delete table_duplicate
table_move table_import table_field_add table_field_change
table_field_duplicate table_field_delete table_views table_view_add
table_view_set table_view_rename table_view_delete table_new table_rename
table_remove board board_add board_remove board_set board_act; export
(shell only). Arguments are the commands' options by name, the
document as \"doc\" and a block as \"at\". `load` is what lib.doc does:
a document's path, title and rev loaded into the script (not shown in the
app; that is `quiet open`).

  quiet call blocks '{\"doc\": \"周报\", \"kind\": \"todo\", \"done\": false}'"),
    (&["mcp"], "quiet mcp [--library DIR]

An MCP server on stdin/stdout with two tools: `quiet` (a command line) and
`quiet_run` (a script). For agents that speak MCP but have no shell. E.g. in
an MCP client's settings: {\"command\": \"quiet\", \"args\": [\"mcp\"]}

  quiet mcp --app [--web DIR] [--library DIR]

Also Quiet itself in the agent's side panel (Codex's MCP Apps): the tools
`open_quiet`, `open_in_quiet` and `search_notes` (the composer's @-mentions),
the page `ui://quiet/panel` and each document as `quiet://doc/PATH`. The page
edits the real files through a server on 127.0.0.1 (a random port, a token of
its own), which takes the same write lock as the app. DIR: the web build
(else QUIET_WEB_DIR, else ../Resources/web beside this program, else the copy
fetched once per version from download.quiet.md, ~11 MB).

  quiet mcp --fetch-web

Fetches that copy now, if it isn't here yet, and prints its folder."),
    (&["folders"], "quiet folders [ls] | quiet folders add PATH [--force] | quiet folders remove NAME|PATH|KEY
quiet folders rename NAME|PATH|KEY NEW | quiet folders order NAME|KEY…

The top-level folders Quiet's sidebar lists on this computer (主页), as
添加文件夹 / 从侧栏移除 in the app keep them: each line is name, path on disk,
key, and `default` for the one new things go to. `add` opens a folder where it
is (nothing is copied; a hidden .quiet folder is made in it); it must exist,
not be open already, not be inside one that is open, not hold one, and not be
a disk's top, the home folder or a system folder. A folder with a great many
files (dependencies and build output not counted) asks first, as the app does:
--force adds it anyway.
`remove` takes it off the sidebar; its files stay as they are. `rename`
renames the folder on disk (重命名); `order` puts the ones named first, in
that order, as a drag in the sidebar. A running
Quiet shows the change within a few seconds. --dry-run checks, writes nothing.

  quiet folders add ~/Documents/Notes
  quiet folders remove Notes"),
    (&["sync"], "quiet sync login [--device | --email [ADDRESS] [--code CODE]] | logout [--everywhere] | status [--json] | check [--json]
quiet sync devices [--json] | devices sign-out ID
quiet sync on FOLDER [--join LIBRARY [--merge]] | off FOLDER | now [FOLDER] [--merge]
quiet sync conflicts [FOLDER] [--json] | resolve DOC --keep mine|theirs|both
quiet sync list-remote | clone LIBRARY DEST | history DOC | restore DOC VERSION | export DEST
quiet sync deploy [--wrangler | --token-stdin] [--name N] [--domain HOST] [--storage auto|do|r2] [--region R] [--quota-gb N]
quiet sync connect LINK | connect ADDR KEY | connect - | recover ADDR [--wrangler | --token-stdin] | server [official|ADDR] | pair | rotate-key | upgrade-server [--name N] [--wrangler | --token-stdin]
quiet sync space [LIBRARY [--history | --duplicates] [--type T] [--sort S] [--limit N] [--offset N]] [--json]
quiet sync space clear LIBRARY [--older-than 30d | --deleted | --internal | --path P…] | remove LIBRARY | purge LIBRARY
quiet sync mirror [URL --in FOLDER [--branch B] [--token -] | --in FOLDER [--repo OWNER/NAME | --create NAME] [--branch B]] [--now] [--off] [--force]
quiet sync e2ee [status] | setup | recover [--code CODE] | recovery-code | pair [--qr] | join [CODE] | allow [ID] [--wait S] | request | remove DEVICE | encrypt FOLDER

Quiet's cloud sync. This computer's CLI and app are one device: one sign-in
(kept in the system keychain), one set of synced folders. `login` opens the
browser to sign in with Google (--device: a code to enter on another device;
--email: a code sent to the address, typed here, or, without a terminal, sent
now and given with --code afterwards);
`logout --everywhere` signs every device of the account out first. `devices`
lists where the account is signed in; `devices sign-out ID` signs one out
(its folders stay on it).
`on` uploads a top-level folder (resumable) and keeps it synced; --join links
it to a library already in the cloud instead of making one; with --merge the
two are put together at once (a file both have, differently, keeps this one
and gets the cloud's as a conflict copy), a copy of the folder kept first,
and a folder syncing with another library moves over to this one. `off` stops; the
files stay. `now` syncs one folder, or every synced one (one that can't says
why on its line, the rest still sync); when both the folder and the
cloud already had files, --merge puts them together. `conflicts` lists the
documents both this device and another changed in the same place, still to
decide (Quiet kept this device's; the app shows a bar on each); `resolve`
decides one: --keep mine leaves it, theirs takes the other device's, both
keeps the two. A file deleted or moved away since: theirs brings their
version back, mine lets it go. `list-remote` lists the
cloud's libraries, `clone` downloads one into a new or empty DEST and adds it
to Quiet's folders. `history` lists a document's cloud versions (DOC as
FOLDER/path or a path on disk), `restore` puts one back (its number or
commit) as a new edit. `export` downloads every library into DEST.
`space` shows the account's cloud space, each library's share by type, its
version history and what clearing would free; `space LIBRARY` lists its
largest files (--history: what older versions hold, --duplicates: files with
the same contents, stored once; --type pictures|attachments|documents|tables,
--sort size|name|time|versions). `space clear` clears a library's version
history: all of it, or only older than a time, deleted files', Quiet's own
(--internal) or some files' (--path, repeatable). `space remove` deletes a
library no folder here syncs with from the cloud (30 days to bring it back);
`space purge` deletes a removed one for good.
`mirror URL --in FOLDER` copies the folder's whole history, one Git commit per
version, to a Git repository (GitHub, Gitea, any https address) and keeps it
there: `sync now` pushes what is new, at most every 10 seconds. One way only:
nothing comes back from it. The folder must sync (its cloud history is what
goes). The token (one that can write
the repository) comes from QUIET_MIRROR_TOKEN or stdin with --token - and is
kept in the system keychain; files over 100 MB stay out on GitHub. With the
GitHub CLI installed and signed in, `--repo OWNER/NAME` (a bare NAME is under
your own account) or `--create NAME` (a new private repository) replaces both
the URL and the token: gh's own sign-in is used, so nothing is copied. Without
URL it lists the mirrors; --now pushes them now; --off stops (the repository
stays); --force overwrites a branch something else pushed to, or starts over
when the folder's history changed (a folder synced with another library).
`e2ee` is end-to-end encryption: contents, names and history encrypted on
the devices, the service holding only what it can't read. `setup` makes the
account's keys on the first device and prints the recovery code, once (28
letters and digits in groups of four, XXXX-XXXX-…); `pair` on a device with the keys shows a code,
`join CODE` on the new one takes it (both show four digits to compare;
--qr: a quietmd://pair link for a phone to scan); `request` on a new device
asks to be let in and `allow` on one with the keys lets it in, as the app's
允许 does (the oldest asking, or ID; --wait S waits that long for one);
`recover` gets the keys back on this device with the code (any case, dashes
and spaces as you like; an older code's 24 words work too); `recovery-code`
makes a new recovery code and prints it once (the one before stops working; no
device keeps one); `remove DEVICE` takes a device off the list (what is
written from then on it can't read);
`encrypt FOLDER` encrypts a synced folder's cloud copy with its whole history
(resumable), after which the service keeps none of it readable. With
QUIET_E2EE=1, folders turned on from then are encrypted from the start.
`check` says which proxy sync goes through and whether the server this
computer syncs with (Quiet's, or your own) and Google's sign-in can be
reached, with a hint when the server can't be. The proxy is HTTPS_PROXY or ALL_PROXY when
set, else the system's (Windows's and macOS's proxy settings, an automatic
PAC setup too); each proxy is tried in turn, then a direct connection.
QUIET_CLOUD_API picks the service (default https://api.quiet.md).

A server of your own: `deploy` puts Quiet's sync server on your Cloudflare
account (the free plan is enough; no Quiet account, no Google sign-in) and
connects this computer to it. It needs a Cloudflare API token, piped in with
--token-stdin or in CLOUDFLARE_API_TOKEN; with neither it prints the page that
makes one with the right permissions. --wrangler takes wrangler's sign-in instead
(`npx wrangler login`, one Allow in the browser; needs Node.js). --domain HOST also serves it on a
hostname of a domain in the account (workers.dev isn't reachable from
mainland China); --region picks where the data lives (enam, wnam, sam, weur,
eeur, apac, oc, afr, me; default: near this computer). It prints a link that
connects any device: `connect LINK` on another computer (`connect -` reads it
from stdin), or `pair` for a one-time code and a QR code to scan with a phone.
`rotate-key` makes a new key (the old link stops working; connected devices
stay). `recover ADDR` makes one with the Cloudflare account the server runs on,
when no device is connected any more and the link is lost (the token kept from
deploying here, else --token-stdin / --wrangler), and connects this computer. `upgrade-server` brings the server to this version. `server` says which
server this computer syncs with; `server official` goes back to Quiet's, and
`server ADDR` to an own one connected before. Each keeps its own sign-in and
folders. `devices` lists and signs out devices of your server too.

  quiet sync deploy --token-stdin < token.txt
  npx wrangler login && quiet sync deploy --wrangler
  quiet sync on Notes
  QUIET_MIRROR_TOKEN=github_pat_… quiet sync mirror https://github.com/me/notes --in Notes
  quiet sync mirror --in Notes --repo me/notes
  quiet sync mirror --in Notes --create quiet-notes
  quiet sync history Notes/周报.xml && quiet sync restore Notes/周报.xml 2"),
    (&["open"], "quiet open DOC[#REF] [--dry-run] | quiet open --folder FOLDER | quiet open --trash

Shows the document in Quiet, scrolled to the block REF names and with that
block selected (REF as `quiet read` takes it: #3~k7f2, #2.1 or a heading's
text), a folder's page (a top-level folder's name opens its own), or the
trash (after `quiet rm`, say). `quiet new … --open` opens what it made. Quiet
is launched if it isn't running. It goes through a quietmd:// link, which only
navigates: it prints the link; --dry-run prints it without opening it. The
link goes to the installed Quiet (a development preview does not take them). With
--library DIR, that folder must be open in Quiet (`quiet folders add`).

  quiet open 工作/周报#风险
  quiet open --folder 工作/项目"),
    (&["duplicate", "cp"], "quiet duplicate ITEM [TITLE]

创建副本: a copy of the document (a 画板, a 数据库, a folder's 正文 too) or
the folder (FOLDER/, with all it holds) beside it, titled TITLE or \"<title> 副本\" as the app names it. Links inside the
copy still point where they pointed.

  quiet duplicate 工作/周报 \"周报 模板\""),
    (&["pin", "unpin"], "quiet pin ITEM… | quiet unpin ITEM…

添加到「置顶」/ 从「置顶」移除: the document or folder shows in the sidebar's 置顶
list (`ls --json` says `pinned`). The file itself is not touched.

  quiet pin 工作/周报"),
    (&["telemetry"], "quiet telemetry [on|off|status]

quiet counts how often its commands run: per day, how many ran and failed and
which commands (by name), under a random id for this computer. Never the
library, documents, titles or arguments. Finished days are sent once a day to
telemetry.quiet.md, with quiet's version and the system (macos/windows, arm or
x86). `status` shows what is kept and waiting; `off` stops it and forgets the
id. Nothing is counted while DO_NOT_TRACK or QUIET_NO_TELEMETRY is set, in CI,
or while Settings › General › Anonymous usage statistics (设置 › 通用 › 匿名使用统计)
is off in Quiet (untouched, it follows Check for updates automatically)."),
    (&["guide", "skill"], "quiet guide
quiet guide import [--in FOLDER] [--lang zh|en]

The full guide for agents: addressing, every command, the script API,
examples. It matches this quiet; the agent skill (npx skills add
s1dashu/quiet-md) carries the same guide as its reference.

`guide import` is Settings › About › Import the latest guide (设置 › 关于 ›
导入最新的开始指南): the Getting started guide (开始指南) that comes with this
version, as a new folder at the top of a top-level folder: \"Quiet Guide\",
or \"Quiet 指南\" in Chinese, numbered when the name is taken. Nothing there
is overwritten; pictures the library already has under another file of the
same name go to .assets/guides-2/ (and so on). --in picks the top-level folder
(default: the one Quiet first put the guide in, else the first); --lang
the guide's language (default: Quiet's, Chinese for 简体中文, else English).

  quiet guide import --in \"Quiet Notes\" --lang en"),
];

pub fn of(cmd: Option<&str>) -> R<String> {
    let Some(c) = cmd else { return Ok(format!("{HELP}\n")) };
    COMMANDS.iter().find(|(names, _)| names.contains(&c)).map(|(_, t)| format!("{t}\n"))
        .ok_or_else(|| fail("usage", format!("no command {c:?}")).hint("`quiet help` lists them"))
}
