# When something isn't right

Your memories are safe. Installing, updating or removing Geniuz never deletes them.

## Geniuz doesn't show up in Claude

First, close Claude all the way and open it again. Closing its window isn't enough.

- On Windows, right-click the Claude icon near the clock and choose **Quit**.
- On a Mac, press Command-Q. If Claude's icon stays in the Dock, Control-click it and choose **Stop Running in Background**.

Still not there? **Ask Claude.** Copy this into a chat:

> Geniuz is installed on this computer, but I don't see it in Claude. Please read https://geniuz.life/help and help me fix it, one step at a time. Ask me before you change anything.

If your Claude can work with files on your computer, as Claude Code can, it can look for itself. If not, it tells you what to click. Any other AI you use can help the same way.

## What Setup's last page may say

| It says | It means |
|---|---|
| Claude already has a Geniuz connection that was set up by hand | Somebody connected Claude to a Geniuz before, perhaps one on another computer. Setup left that alone. If it's what you want, there is nothing to do. If not, ask Claude, as above |
| Setup couldn't connect Geniuz to Claude | Claude's own settings couldn't be read. Ask Claude, as above |
| My memory is still in its old place | An older Geniuz kept your first folder apart from the others. It works as before, and the next update tries to move it again. There is nothing to do |

## For the AI that is helping

This part has the technical facts, so that you don't have to guess.

- Claude Desktop reads its servers from `claude_desktop_config.json`, only when it starts. On Windows the file is in `%APPDATA%\Claude\`, and for the Microsoft Store version in `%LOCALAPPDATA%\Packages\Claude_...\LocalCache\Roaming\Claude\`. A computer can have both. On a Mac it is in `~/Library/Application Support/Claude/`, on Linux in `~/.config/Claude/`.
- `geniuz mcp status` says what is in each file: whether Geniuz is there, which program it starts ("Binary"), and which memory folder it is given ("Data folder"). It only reads. It also says "installed" of an entry somebody made by hand, so the Binary line is the one that tells: if that isn't a program called `geniuz`, it is the entry described next.
- Geniuz's entry is called `Geniuz`, under `mcpServers`. An entry of that name, in any capitals, that starts something else (`ssh`, `wsl`, `docker`, a script) was made by hand and leads to a Geniuz elsewhere. An install leaves it as it is. Given another name, such as `geniuz-other`, it does what it did before, and there is room for this computer's own. An entry with a `url` and no `command` is left too, though Claude Desktop itself passes over such an entry in this file.
- A file that isn't valid JSON, often because of one comma too many, is left as it is too. The other entries in it belong to other programs and can hold keys, so they are best neither changed nor repeated in the chat. A copy made first is a way back.
- Once the file is in order, Claude can be connected. On Windows, running Setup again does it, and gives Claude the memory folder chosen there. On a Mac it is **Connect to Claude Desktop** in the Geniuz menu, and on Linux `geniuz mcp install`. Then Claude has to be closed all the way and opened again.
- `geniuz mcp install` works on Windows too, but the memory folder matters. An entry that already names one keeps it. A new entry names none, and Claude then uses the default folder, `.geniuz` in the person's own directory. For somebody who chose another folder in Setup, Geniuz would look empty, though nothing is lost. `echo %GENIUZ_HOME%` in a new Command Prompt shows the folder that was chosen, and `geniuz mcp install --env "GENIUZ_HOME=<that folder>"` gives it to Claude. Running Setup again needs none of this.
- On Windows, Setup writes what it found into a file in `%TEMP%` whose name begins with `Setup Log`.
- The first folder of a Geniuz before 5.3.1 is moved by `geniuz folder move-first`, with Claude and Geniuz closed. It makes a backup first, and says why where it can't. It doesn't look at other computers. Where the same memory folder is used on another one, Geniuz there has to be 5.3.1 or later before the command is run. Setup asks about this, and somebody may have said no on purpose.

## Something else

Tell us what happened: [github.com/jackccrawford/Geniuz/issues](https://github.com/jackccrawford/Geniuz/issues). Please leave out anything private; everyone can read that page.
