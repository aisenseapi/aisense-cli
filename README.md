# aisense

The AI SENSE command line. `aisense tunnel` gives a service on your own machine a temporary public address, so a
webhook can reach it while you work on it. [The free tools](#the-free-tools) are commands too, such as
`aisense hash_data` and `aisense create_qr_code`. Neither needs an account.

The guides are at <https://aisense.no/tunnel> and <https://aisense.no/command-line>.

## Get the program

On Linux:

```sh
curl -fsSL https://github.com/aisenseapi/aisense-cli/releases/latest/download/aisense-linux-x64.tar.gz | tar -xz
cd aisense-linux-x64
```

On a Mac, with an Apple or an Intel processor:

```sh
curl -fsSL https://github.com/aisenseapi/aisense-cli/releases/latest/download/aisense-macos.tar.gz | tar -xz
cd aisense-macos
```

On Windows, in PowerShell:

```powershell
curl.exe -fsSLO https://github.com/aisenseapi/aisense-cli/releases/latest/download/aisense-windows-x64.zip
tar.exe -xf aisense-windows-x64.zip
cd aisense-windows-x64
```

Linux on ARM has `aisense-linux-arm64.tar.gz`. `SHA256SUMS` in each release has the checksums of its archives. The
program is one file. Run it where it lies as `./aisense`, on Windows as `.\aisense.exe`, or put it in a folder of your
`PATH` to write `aisense` as below.

## A webhook on your own machine

```sh
aisense tunnel 3000 --path /hooks/demo --public --once
```

```text
Connecting...
AI SENSE Tunnel
Local        http://127.0.0.1:3000/hooks/demo
Public link  https://aisense-k7mx92.tunneltest.net/hooks/demo
Access       Anyone with the link, POST only
Expires      in 60 minutes, or press Ctrl+C to stop
Report       https://tunneltest.net/report
```

The address passes calls to one path on one port, until its time is up, its calls are used or you press Ctrl+C. Then
it is closed, and the same address is never opened again.

Leave out `--public`, and a caller needs a key. The program writes it to a file you name, and the caller sends it as
`Authorization: Bearer` with the key after it:

```sh
aisense tunnel 3000 --path /events --max-requests 10 --ttl 30m --visitor-key-file visitor.key
```

| Option | Meaning |
|---|---|
| `<port>` | The port of your service on 127.0.0.1, from 1024 to 65535 |
| `--path` | The one path that can be called. No query, no dot segments. The default is `/` |
| `--public` | Anyone with the link may call the path. Without it a caller needs the visitor key |
| `--visitor-key-file FILE` | Where the visitor key of a private tunnel is written, as a new file. The file goes when the tunnel ends |
| `--once` | Close after one delivered call |
| `--max-requests N` | Close after N calls, 1 to 10000. The default is 1000 |
| `--ttl` | How long the tunnel lives, one minute to 24 hours: `90s`, `15m`, `2h`. The default is `60m` |
| `--mode` | `webhook`, which is the default. `preview` is refused: the page preview is not built |

Git Bash on Windows turns a word that begins with a slash into a place on the disk. Put `MSYS_NO_PATHCONV=1` before the
command there. PowerShell and the command prompt leave the path as it is.

## What a call can carry

A call is a POST with a body of up to 1 000 000 bytes: JSON in any form, `application/x-www-form-urlencoded`,
`text/plain` or `application/octet-stream`. The headers a sender signs and describes its webhooks with reach your
service, so it can check who sent them. `src/headers.txt` lists them by sender, among them Stripe, GitHub, GitLab,
Shopify, Slack, Discord, Linear, Twilio, PayPal and all who use Standard Webhooks. Other headers and cookies stay out.

The answer of your service goes back with its status and up to 5 000 000 bytes. JSON is passed on as JSON, and
everything else as plain text, HTML with it, so no one can show a web page from a tunnel's address. A redirect is not
passed on.

## The free tools

Every free tool of AI SENSE is a command. What a tool takes is written `name=value`:

```sh
aisense tools hash
aisense hash_data --help
aisense hash_data algorithm=sha256 data=hello
aisense create_qr_code text=https://example.com --save qr.png
aisense generate_uuid --get uuid
```

`aisense tools` lists them all, and a word after it finds those that have it. The program asks the service for the list and
keeps a copy for up to a day, so a new tool is a new command in the program you already have.

| You write | What it means |
|---|---|
| `name=value` | Words, a number, `true` or `false`, or JSON, by what the tool takes |
| `name=@file` | The value from a file. Where the name ends in `_base64` the file goes in as it is, and the program encodes it |
| `name=@-` | The value from standard input |
| `name=@@value` | A value that itself begins with `@` |
| `name=a name=b` | A list, one item at a time. The whole list as JSON in brackets works too |
| `--save FILE` | Keeps the file in the answer. Nothing is written over |
| `--get FIELD` | Prints one field alone, with a line break after it. `a.b.0` reaches into the answer |
| `--json` | Prints the answer as JSON on one line, also when the tool says no |
| `--help` | What the tool does and what it takes |

- **A call is sent once.** When no answer comes, the program tells you that the tool may have done its work, and leaves
  the next step to you.
- **An answer is given in full.** Some hold a key that is shown once. If the field you name after `--get` is not there,
  the whole answer stands on standard error. A file that may not come again is kept in the folder you stand in, also
  when you left out `--save`.
- **Keys can stay out of the history.** Write `owner_token=@token.txt`. The line break an editor ends a file with is left
  out of a key.
- **The program keeps the list of tools, and nothing you send or receive.**
- **A call holds at most 256 KB** with everything in it. `POST` a larger file to
  `https://aisenseapi.com/services/v1/storage`, and give the tool the `storage_id` from the answer.

The exit status is 0 when the tool did what was asked. Otherwise it is 1, with the reason on standard error.

Windows PowerShell 5.1 takes the quotes out of JSON in a command. Put the JSON in a file there, and write
`name=@file.json`. Git Bash turns `data=/a/b` into a place on the disk too, so `MSYS_NO_PATHCONV=1` helps here as well.

## What the tunnel holds to

- **One target.** The port and path are chosen at the keyboard. Every call from the service is checked against them
  again before anything goes to the port: the method, the exact path, the headers that may pass and the size. A call
  for anything else is answered with an error and reaches nothing.
- **Three keys, made here.** The owner, connector and visitor keys are 32 random bytes each. Only their SHA-256 goes
  into the request for a tunnel. No key is printed or written to a log.
- **One host for the connector key.** The answer to the request has to name exactly the tunnel asked for, at
  `wss://connect.tunneltest.net/v1/<id>`, or nothing connects.
- **Nothing shown before ready.** The public link is printed only after the service has said `ready` for this tunnel
  and this deadline.
- **No redirect, no proxy, no second try.** The call to your service is sent once. A redirect from it is neither
  followed nor passed on.
- **No reconnect.** A tunnel that has lost its connection is ended, and you start a new one.
- **A stop cleans up.** Ctrl+C is heard from before the tunnel is asked for, also while it connects and while a large
  answer is being sent. The visitor key file is removed, the service is asked to end the tunnel, and the program says
  so. Closing the terminal window on Windows, a service manager's stop and a shutdown are the same wish. A second
  Ctrl+C ends the program at once. A program that is killed leaves its key file, and its tunnel is ended by the
  service when the connection is gone. A hangup on Linux and macOS is left alone, so `nohup` keeps its meaning.

## Building and testing

With Rust 1.88 or later:

```sh
cargo build --release
cargo test
```

The program is then `target/release/aisense`, and `aisense.exe` on Windows.

`build.sh` makes what is given out: it tests the program, builds it, packs it with its licenses into `dist/` and tries
what comes out of the archive. The workflow `build` runs it on Linux, Windows and macOS. The program for Linux needs no
library of the machine, the one for macOS is for both kinds of Mac, and the one for Windows needs no Visual C++ package.

```sh
bash build.sh windows-x64 x86_64-pc-windows-msvc
```

`try-live.py` opens two private tunnels through the live service, sends made-up content through them and calls three of
the free tools, on Linux or macOS. `try-public.py` tries public tunnels, and holds tunnels open while the operator tries
the stops. The workflow `live` runs either with the programs of a build.

The `lab` feature is for a test chain on one machine: `AISENSE_TUNNEL_LAB_API` and `AISENSE_TUNNEL_LAB_CONNECT` then
name loopback for the API and the connect host, without TLS. A build without the feature ignores both, and a test
holds it to that. A release is built without it.

| File | What it is |
|---|---|
| `src/main.rs` | The command line |
| `src/relay.rs` | A tunnel from start to stop: the request, the socket, the calls and the end |
| `src/control.rs` | The calls to the API, and the check of the answer before anything connects |
| `src/tools.rs` | The free tools as commands: the list, the arguments and the answer |
| `src/tools/tests.rs` | Their tests, against a small server of their own that counts what it gets |
| `src/forward.rs` | One call to your service, read under a limit |
| `src/local.rs` | The rules for what may reach the port |
| `src/headers.rs`, `src/headers.txt` | The headers and the kinds of body that may, and whose each header is |
| `src/stop.rs` | The wish to stop, heard by one listener for the whole run |
| `src/keys.rs` | The keys and their verifiers |
| `licenses.mjs` | Gathers the license texts of the packages the program is compiled from |
| `build.sh` | Builds, tests and packs the program |
| `try-live.py`, `try-public.py` | Try the program against the live service |

## License

aisense is under the MIT license, see `LICENSE`.

The packages it is compiled from have their own licenses. Their texts are in `vendor/THIRD-PARTY-LICENSES.txt`, and
`aisense licenses` prints them. After a change of `Cargo.lock`, `node licenses.mjs` writes the file anew from the
packages cargo has fetched.
