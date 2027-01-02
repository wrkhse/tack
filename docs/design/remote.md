# Services on another machine

**Replaced:** a whole plugin now runs on a server instead, as [Sourcefed's page](https://github.com/wrkhse/sourcefed/blob/blood/sourcefed/README.md#on-a-server) shows. This stays as
a record.

A design, not built. **A plugin asks for everything through Tack's services, so another machine can answer any of them.** The plugin's
code does not change, and does not know.

## What it is for

| The plugin runs | It uses                | For example                                                           |
| --------------- | ---------------------- | --------------------------------------------------------------------- |
| Here            | Files there            | An agent on your laptop edits a project on a server                   |
| Here            | The daemon there       | Watches go on while your laptop sleeps, and events reach your session |
| There           | Files here             | A watch on the server reads a file on your laptop                     |
| There           | Sites or programs here | A watch on the server uses a sign-in that only your laptop has        |

Today there is only the first: `TACK_WORKSPACE='|ssh server files reach /srv/project'`.

## What you write

On the laptop, `~/.tack/machines.json` names each machine once, with the command that reaches it:

```json
{
  "server": {
    "run": ["ssh", "server", "tack", "link"],
    "gives": { "files": ["~/notes"], "sites": ["intranet.example.com"] }
  }
}
```

- **`run`** can be anything that connects two standard streams, such as `ssh` or `docker exec -i`. That program takes care of who may connect
  and of the encryption. Tack does neither.
- **`gives`** is what the other side may use of this one. Without it, that is nothing.

Then a machine's name goes in front of a folder, or beside a service:

| Where                        | Written as                                                  | Means                              |
| ---------------------------- | ----------------------------------------------------------- | ---------------------------------- |
| `TACK_WORKSPACE`, or a watch | `server:/srv/project`                                       | The files are there                |
| `~/.tack/access/PLUGIN.json` | `"from": { "daemon": "server" }`                            | The daemon there keeps the watches |
| The same file, on the server | `"sites": { "intranet.example.com": { "from": "laptop" } }` | The laptop makes that request      |

## How it works

**One connection for each machine, and both sides ask over it.** A server usually cannot reach a laptop, so the laptop connects, and the
server's questions come back the same way.

- **The daemon holds the connection,** since it is the one program that stays. Other programs ask their own daemon, as they do now.
- **It connects when something needs the other machine,** and again after a break, waiting longer each time.
- **The messages are JSON-RPC,** one on each line. Blood's `jsonrpc` package does the format, and lets one side both ask and answer. We
  write the connection, and one function that hands each question to the service it is for.
- **Many questions can be open at once,** so a slow one does not hold up the rest.
- **Each side looks at its own list before it answers.** The other side's word for what it may do counts for nothing.
- **Tokens stay where they are.** The machine that has the token makes the request, and only the answer travels.

## When something goes wrong

| What happens                         | What the plugin gets                                                            |
| ------------------------------------ | ------------------------------------------------------------------------------- |
| The other machine is away            | A refusal, `away`. A watch says so, keeps its state and goes on when it is back |
| The connection breaks during a read  | It is asked again                                                               |
| The connection breaks during a write | A refusal that says it may have happened. It is never done twice by itself      |
| An event or an order to the daemon   | It has an ID already, so sending it again does nothing twice                    |
| The other side has an older Tack     | A refusal that names the service it does not have                               |

A trace goes on over the connection, so `logs` shows which machine did each step.

## What it replaces

`lib/runtime/workspace/link.blood`, 230 lines that only carry files in one direction, and its `reach` command. **How long the new one is, nobody
knows yet.** That is what the trial is for.

## Building it

1. **A trial, to throw away.** Two daemons on one machine, one connection, a question in each direction at once, and a kill at the worst
   moment. It has to answer three things: how many lines it takes, how much slower a file is read than now, and how to send files that
   are not text, which JSON cannot hold as they are.
2. **Files,** in both directions. Removes `link.blood`.
3. **The daemon there,** with events that reach a session here.
4. **Sites and programs** from the other machine.

## To decide

- **May a connection go without a daemon?** Today a plugin with only tools never starts one. If its files are elsewhere, it would.
- **Must the server have the plugin too?** For files and sites, `tack` alone could answer. For watches the plugin has to be there.
