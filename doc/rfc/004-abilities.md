# RFC-004 - Abilities You Add to PR3

Part of the [PR3 documentation](../README.md).

**Status:** Proposed, in discussion with the owner (28 December 2026). The order of the first three abilities and the languages are settled; [Sec. 13](#13-decisions-for-the-owner) lists what is open. Steps 1 to 4 of [Sec. 9](#9-order-of-work) are built, steps 3 and 4 for review. Step 5 gave its answer: Programming needs no model of its own ([Sec. 8](#8-when-an-ability-gets-its-own-model)). PR3 offers no ability yet: Programming waits for its guide to be on GitHub and for the security review of its box. **Purpose:** keep today's PR3 as the base and let the user add abilities on top, so that PR3 finishes harder work: first Programming, then Gaming in 2D and 3D, then Animation.

## 1. Proposal

An **ability** is a small package that teaches PR3 one kind of work. It holds instructions, the tools it may use, the limits it needs, a way to check its own results and, only if it earns its place, a model.

Three rules shape everything else:

1. **The base stays whole.** Chat, voice, memory, documents, research and workbooks work without any ability. Removing an ability never touches them.
2. **Every ability checks what a program can check.** Code is run, totals are recalculated, games are played. What only a person can judge, such as fun or beauty, is left to the user, and PR3 says which is which.
3. **One model, unless it cannot do the work.** An ability uses the model PR3 already runs. Another model joins only if it beats that one on the ability's own tasks, or if the work is something the base model cannot produce at all, such as realistic video.

## 2. Why tools and checks come before models

The [hard task suite](../../bench/hard/README.md) ran Qwen4-35B-A3B on 36 tasks that a program scores, twice, with different random seeds. The model and tasks were the same. Only PR3's limits changed: those of typed chat today, and those of deep work as built in step 2 of [Sec. 9](#9-order-of-work).

| Tasks, both runs | Today's limits | Deep work |
|---|---:|---:|
| Easy controls | 12 of 12 | 12 of 12 |
| Puzzles and planning | 3 of 20 | 18 of 20 |
| Writing a function | 1 of 16 | 8 of 16 |
| Fixing a small project | 2 of 12 | 8 of 12 |
| Searching records | 2 of 12 | 12 of 12 |
| **Total** | **20 of 72** | **58 of 72** |

The two runs agree: 11 against 28 of 36 tasks in the first, 9 against 30 in the second. Deep work lost one task that today's limits had solved. The tasks were written for the suite and partly chosen to need room, so the scores compare settings and do not predict daily use. Three things stand out:

- **The model PR3 already ships had much more to give.** No download was needed for that gain.
- **Thinking does not replace running the code.** Writing a function is the weakest family, and the only one about code in which the model cannot run anything. Six of the eight functions that failed stop with a Python error, which one test run would have shown.
- **It costs time.** A typical task went from 14 seconds to 2 minutes, and the longest took 24 minutes.

A second large model also has a price. Qwen4 is a 33 GB download that PR3 offers to computers with at least 48 GB of memory. Such a computer cannot hold a second model of that size beside it, so PR3 would have to swap them during a task.

## 3. What is in an ability

One manifest per ability in [`config/pr3.toml`](../../config/pr3.toml), beside the models:

```toml
[ability.programming]
name = "Programming"
about = "Changes a program in a folder you choose, runs its tests, and shows you every change before it is applied."
version = 1
needs = { device = "mac", memory_gb = 48 }
permissions = ["workspace.read", "workspace.write", "program.run"]
tools = ["list_files", "search_files", "read_file", "replace_text", "write_file", "delete_file", "run_check"]
check = "run_check"
limits = { context = 65536, answer = 16384, thinking = 16384, rounds = 40, calls = 200 }
guide = { revision = "…", file = "programming.md", sha256 = "…", size = 0 }
# model = "…"   Added only when Sec. 8 says so.
```

| Part | Where it comes from |
|---|---|
| Manifest | Ships inside PR3, so that no download can widen what an ability may touch. A new ability or version therefore comes with an app update. |
| Guide | A text file of at most 32 KiB in the folder `ability` of PR3's own repository. Downloaded, resumable, and pinned to a commit, size and SHA-256, as [models](../../app/pr3-app/src-tauri/src/models.rs) are today. |
| Model | Downloaded like today's models, if Sec. 8 ever adds one. Not built: a manifest that names one is refused. |
| Tools | Ship inside PR3, reviewed, and stay off until an ability turns them on. [ADR-004](../adr/004-wasm-tool-runtime.md) chose this for tools, and the app stores restrict downloaded code. |
| Limits | Applied only while the ability is in use, and cut to what the device can hold. |

So the first download of Programming is tiny. It becomes large only if a model joins it.

**Permissions.** There are three: read the folder the user chose, change files in a copy of it, and run programs without network access. Adding an ability agrees to the ones on its card. An ability may use a tool only if its manifest lists the tool, the user agreed to everything the tool needs, and this version of PR3 still allows it. Verus proves that rule for every input ([Sec. 12](../quality-gates.md)). An update that needs more says so on the card, and the old version works until the user agrees.

## 4. What the user sees

- **Settings → Abilities.** One card each: what it does, download size, what the device needs and what it may touch. Download, update, remove.
- **In a chat.** The user picks an ability beside the Web switch. PR3 may also offer one that fits the request, in one line: "Use Programming for this?" One tap starts it, and the first time the user also picks the folder. It never starts or downloads an ability by itself, because the work takes minutes and changes files. Before release the offers are tested on ordinary questions; if they come too often, they stay off.
- **During long work.** The current step, the time so far and **Stop**. The user can leave the chat and return, as with other tasks.
- **At the end.** What changed, which checks ran and their result. If a check did not run, PR3 says that instead of claiming success.

**What step 3 built of this:** the cards, the choice per chat, Stop, and the line at the end that says whether the check passed, failed, did not run, or ran before the last change. PR3 writes that line from its own record, so the model cannot claim a check.

**What step 4 added:** a folder button beside the ability, each step in words, and a card at the end of the chat with every changed file, its differences and **Apply to my folder**, **Discard** and **Undo**. Still missing is PR3 offering an ability by itself; the user picks it.

**One message, one kind of source.** With an ability, a message uses no Web, attached files, saved documents, memory notes or deep work switch. An ability cannot use a tool that needs the user's approval, so it cannot send anything. A thread that already read outside text needs a new thread for an ability. Spoken messages and calls stay as they are.

Only the chosen ability's tools and guide enter the prompt. Adding ten abilities does not slow down or confuse an ordinary chat.

## 5. The first ability: Programming

1. **Pick a folder.** Today's folder grants only read. Programming asks for a separate permission to write, for one folder.
2. **Work on a copy.** Changes go to a copy of the folder. The user reviews the differences, then applies or discards them. PR3 never pushes, publishes or installs anything.
3. **Run and check.** PR3 runs the project's tests, reads the failures, fixes them and runs them again. Without tests, it writes a small one and says so. Canvas already does a simple form of this: it starts each program once and rewrites it if it fails.
4. **Keep programs in a box.** They run without network, without access to other files, and with time and memory limits. The suite does this on macOS with `sandbox-exec`. Windows and Linux need their own version, so the first release is for the Mac.
5. **Treat project files as data.** A README or code comment cannot grant a permission or start an action.
6. **Rust, Python, TypeScript with JavaScript, and WebAssembly. Rust is the default for new programs.** A small set keeps the tools, the box and the task suite small.

| Language | For | Check |
|---|---|---|
| Rust | Programs, tools and games, in the browser too through WebAssembly | The compiler, Clippy, then the tests; Verus for a rule that must always hold (Sec. 14) |
| TypeScript | Web pages and existing web projects; it becomes JavaScript, which PR3 already runs | Type check, then the tests |
| Python | Scripts, data and automation | Runs the tests |
| WebAssembly | What a Rust program becomes to run inside PR3, on every device | The checks of the Rust it is built from |

**Where the programs run.** On the computer, Rust, Python and TypeScript programs run in the box, with the tools installed there. Inside PR3, on every device, there are two runtimes and no third:

| Language | Inside PR3 | Today |
|---|---|---|
| Rust | WebAssembly | PR3's own reviewed tools run this way: with Wasmi in the app, with the browser's engine on the web ([ADR-004](../adr/004-wasm-tool-runtime.md)). Canvas still refuses WebAssembly. Programs that PR3 writes will use it there too, once that is built (Sec. 9, step 6). |
| TypeScript, JavaScript | JavaScript | Canvas runs it in the [sealed worker](../security.md#programs-the-model-writes). |
| Python | Not available | It needs the Python on the computer, so it never runs on a phone. |

A phone runs a finished program but does not build one from Rust, because the compiler is on the computer. Games in Rust need WebAssembly in Canvas. That is one more permission for its sealed frame, so it gets a security review before it ships.

Safe Rust rules out most memory errors at compile time, PR3 can fix what the compiler reports, and Verus can prove a rule that must always hold (Sec. 14).

**What is built.** All six rules above hold in the app on a Mac:

- [`pr3-workspace`](../../crate/pr3-workspace) copies the folder, without secrets, and holds the seven tools. Before each message the copy takes over what the user changed in the folder since. A file that both changed stays as PR3 has it, and applying it stops with a message instead of writing over the user's version.
- `run_check` finds the project's parts by their files. For Rust it runs the tests, Clippy and, if the project names it, the WebAssembly build. For TypeScript and JavaScript it runs the project's own type check and tests, for Python the tests. A check in which no test ran counts as failed.
- [Security](../security.md#the-project-folder-and-its-box) describes the box, how it is tested and what it does not stop.
- The guide is [`ability/programming.md`](../../ability/programming.md). It asks for the project's rules first, then the smallest change, then a test for each rule that has none.

Not possible yet: tests that talk to a server on the same computer, packages that are not installed, and packages of a Node workspace that link to each other. PR3 does not format the code either, so a project that uses `cargo fmt` or Prettier needs one run of it after applying.

**What it achieved** on 26 December 2026, with Qwen4-35B-A3B on the six project tasks of the hard suite, twice with different seeds:

| | Deep work (step 2) | Programming |
|---|---:|---:|
| Solved | 8 of 12 | **10 of 12** (5 and 5 of 6) |

- The task it missed both times asks for a settings loader with many small rules. PR3's own tests passed, and the hidden ones found a rule it had read differently or overlooked. In both answers it named rules it was not sure of.
- Twelve results are few, and the guide was written after seeing where deep work failed on this suite. So the gain is likely, not proven. Real projects chosen by the owner are the better test, and they are still open.
- Other work ran on the Mac at the same time, so the times of these runs say nothing. After them, four small faults in the copy and one in the box were fixed. The guide stayed the same.

Two made-up jobs also ran in PR3's own window, from choosing the folder to **Apply to my folder**, and were judged by tests that PR3 never saw:

| Job, in Rust | Time | Hidden tests |
|---|---:|---:|
| Correct a small expense program and give it a new option | 9 minutes, beside another run | 4 of 5: a line of only spaces did not count as blank |
| The rules of a small grid game, from an empty folder | 7½ minutes | 5 of 5 |

The first try of the game was stopped after 25 minutes, beside another run. The game itself was right after six, but Qwen kept drawing the small maps in its own tests wrongly and repaired them one by one. A job ends after 40 steps at the latest.

Rust alone is possible, but a web page still needs a little JavaScript to reach the browser, and most existing web projects are written in JavaScript or TypeScript.

PR3 gets good at Rust without training its own model. Qwen writes the code; PR3 runs the compiler, Clippy and the tests, gives the errors back, and repeats until they pass. It also needs more steps than today and good Rust examples and documentation to look up. A set of Rust tasks in the hard suite measures the progress, and Rust is ready only when PR3 solves them reliably.

Rust is also what PR3 itself is written in, so the question was whether its model can work on it. PR3's own Qwen4 file took a test on 26 December 2026, with deep work as the app ships it.

**Working on PR3 itself.** [bench/repair](../../bench/repair/README.md) puts 21 real bugs back into PR3's Rust code. Qwen gets a report that does not say where the cause is, and PR3's own tests judge the result, hidden ones among them.

| Part | Fixed |
|---|---|
| Core | 7 of 8 |
| Tools | 3 of 3 |
| Memory store | 1 of 1 |
| **All that were tried** | **11 of 12** |

The run stopped there, as planned beforehand: with 11 fixed, most of the 21 are fixed whatever the other nine do. The median repair took 10 minutes, and 26 of 35 builds worked. The one failure ran out of its 25 minutes on long rules about invisible characters and left a bracket open, which is not a matter of the language.

**Decision: Rust**, for PR3 itself and as the default for new programs. An early comparison with C++ and C on small programs was stopped and removed. Qwen wrote better C++ at the first try, but there was no clear difference once it could build and test.

What the repair test does not show: nine of the bugs were not tried, it ran once, and none of the work was a whole new feature.

PR3 uses the language tools already on the computer and says which one is missing; it installs none. The suite now has four larger tasks in Rust and two in TypeScript. In the first run of [Sec. 8](#8-when-an-ability-gets-its-own-model), Qwen4 solved one of the four and neither of the two, so by the measure above neither language is ready for programs of that size.

## 6. The second ability: Gaming, 2D and 3D

Gaming comes before Animation because an animation is a game scene without a player. It uses Programming's loop: write the files, run them, read what went wrong, fix it.

| | Canvas today | Gaming |
|---|---|---|
| Size | One program, up to 32 KiB, written in one pass | Several files, with levels, and artwork made by code |
| Drawing | 2D, or WebGPU when asked for | 2D, and 3D through a library inside PR3 |
| Check | Starts it, watches its first second, rewrites it once if it fails | Plays it, fixes what failed and plays it again |
| Sound | None | Effects and simple music made by code |
| Progress | Nothing is saved | Scores and levels, kept by PR3 for that game |

1. **2D is built first, then 3D. Gaming is finished when both work.** They share the rules, input, sound, saving and checks, so 3D adds only the scene, camera, light and shapes.
2. **3D needs a library that ships with PR3.** These programs have no network, and the sealed worker removes `importScripts` before they start. An existing open-source library is reviewed and pinned like any other dependency. three.js is the first to try: it must run in the worker, fit the size budget and work on each device. The model writes scenes with it instead of raw WebGPU.
3. **PR3 plays each game.** Every game reports a small state, such as score, position and whether it is over. PR3 sends keys and taps and checks that the game starts, responds, can be won or lost, and starts again. In 3D it also checks that the player is in view and that the controls move it. The user judges whether it is fun.
4. **The sealed worker stays.** [Its rules](../security.md#programs-the-model-writes) do not loosen. Sound and saving each need one new, narrow way out of it: a list of sounds that the card plays, and a small value that PR3 stores. Both need a security review.
5. **Made on the computer, played where PR3 runs.** A finished game needs no model, so a phone could play it. 3D on phones is promised only after it is measured there.

## 7. The third ability: Animation

Animation uses Gaming's scenes and adds **Record**:

1. **A script in place of a player.** It says what happens when: the ball enters at 2 seconds, the camera zooms at 4.
2. **Exact timing.** PR3 draws each frame at its own time, in order. The video is smooth even when the computer draws slower than it plays.
3. **A draft first.** The user sees a quick draft of each scene and changes it before the full recording.
4. **A video file, with sound.** The encoder is still to be chosen for each system.
5. **Checks.** PR3 checks length, picture size, missing or empty frames, and that every scene in the script is there. The user judges how it looks.

It draws, it does not film: shapes, charts, characters made by code and explainers. Realistic video is a separate ability, Movie ([Sec. 10](#10-adding-the-next-ability)).

## 8. When an ability gets its own model

**If the base model can do the work,** a candidate must pass all four on the ability's tasks, over at least three seeds, with the same limits and tools as the base model:

- It solves clearly more tasks, beyond what chance explains.
- It loses none of the easy controls.
- It fits the device, including the time to swap models.
- Its licence allows PR3 to offer it, and the download is pinned.

**Two candidates were tested for Programming:** Qwen3.8-27B, because PR3 already offers it, and Qwen3-Coder-Next, for computers with much more memory.

**The answer is no for both** (28 December 2026). Programming ships without a model and uses Qwen4, which PR3 already runs. The rule, the tasks and the limits were written down before the first run. The tasks are the hard suite's six small projects and ten new, larger programs in Rust, Python and TypeScript, judged by hidden tests.

| First run (seed 7) | Qwen4-35B-A3B | Qwen3.8-27B | Qwen3-Coder-Next |
|---|---:|---:|---:|
| Small projects solved | 5 of 6 | 3 of 6 | 1 of 6 |
| Larger programs solved | 1 of 10 | 0 of 10 | 0 of 10 |
| **Both** | **6 of 16** | **3 of 16** | **1 of 16** |
| Easy controls solved | 6 of 6 | 6 of 6 | 6 of 6 |
| Stopped at 25 minutes | 7 | 13 | 6 |
| Writes, in tokens a second | 45 | 11 | 48 |
| Size of the files | 32.9 GB | 19.0 GB | 48.4 GB |

- **How it was settled.** With seeds 8 and 9, Qwen4 repeated the six tasks it had solved, and solved five and then two of them. Each candidate then went on, its shortest tasks first, until it could not have won even by solving everything left. That took 20 more runs for the 27B, which solved five, and nine for the coder, which solved one. What Qwen4 did not repeat counted as failed for it, which favours the candidates. This order was chosen after the first run; the rule was not changed.
- **On the runs both have done,** Qwen4 solved 12 of 25 against 8 for the 27B, and 10 of 21 against 2 for the coder.
- **The 27B is too slow for this work.** 27 of its 36 runs were stopped at 25 minutes. Of the nine it finished, it solved six. So the result does not say that it reasons worse. The app has no such time limit, but the same work would take about four times as long. It is what PR3 runs on computers with 30 to 48 GB, which is one more reason for Programming to ask for 48.
- **The coder does not work well with PR3's tools.** It does not think before a step. It asked for tools and arguments that PR3 does not offer and repeated them after a refusal, and it often stopped as soon as the visible tests passed. PR3 cannot run its chat format yet, so it ran from a copy of PR3 that writes it, checked against the maker's own template. It also spent about two thirds of its time on the larger programs reading the conversation again, but it solved only two of the 13 runs it finished.
- **Memory, swapping and licences** were not looked at further, because both had failed the first condition.
- **Larger programs are still beyond PR3.** Qwen4 solved one of the ten, and not again in two more tries. In the first run, seven of its nine failures ran out of time and two had one detail wrong. Programming is for small projects for now.

The tasks are few, were written for the suite, and ran on one Mac (M2 Max, 96 GB). Programming's guide was written while testing with Qwen4 on the small projects, which may favour it there. A new model can be put to the same test with [`compare.py`](../../bench/hard/README.md#compare-models).

**If the base model cannot do the work at all,** the ability brings its own model. Realistic video is the example. There is no base score to beat, so candidates are compared with each other. The last two conditions still apply, and the card shows the download size and the measured time for one clip before the user downloads anything.

Only one large model is loaded at a time. For a movie, the base model plans the scenes and then makes room for the video model.

## 9. Order of work

Each step ends with something to measure. The next one starts only if the result holds.

| Step | What | Done when |
|---|---|---|
| 1 | Stop ending long tasks early: refuse a pointless repeat instead of ending the turn, return to work when the answer step asks for a tool, and answer a message's calls in the order they were made. **Built, for review.** | The project tasks no longer end in either error. On the first run all six ended with an answer; before, three did not. Three of six were solved, against four before, so this makes PR3 finish and does not by itself make it solve more. |
| 2 | Deep work on computers: raised limits, progress and Stop, for the base model. Thinking before a tool step gets its own allowance that ends in a decision: one project spent 32,000 tokens thinking and changed nothing. **Built, for review.** Both seeds repeat the gain (Sec. 2). With Qwen4 it takes about 1.5 GB more memory while it runs, 2.0 GB in all beside the 31 GB model. Not yet tried on a 48 GB computer, so this step is not finished. | The suite repeats its gain on two seeds, and memory use is known on a 48 GB computer |
| 3 | The ability package: manifest, download, Settings card, choice per chat. **Built, for review**, and tried with a test ability in the app's own window: added, stopped, resumed, used, updated, killed during the update, and removed. A saved memory and the ordinary chat were the same afterwards. Not yet tried on a phone or on Windows. | An ability can be added, updated, interrupted and removed without touching the base |
| 4 | **Programming** on the Mac, as in Sec. 5. **Built, for review.** It solved 10 of 12 project tasks, against 8 with step 2. Open: real projects of the owner's, and the security review of its box. | It beats step 2 on the project tasks and on real small projects chosen by the owner |
| 5 | Compare models for Programming. **Done.** Neither Qwen3.8-27B nor Qwen3-Coder-Next beat Qwen4, so Programming ships without a model. | Sec. 8 gives a clear yes or no |
| 6 | **Gaming in 2D**: files, sound, saved progress, WebAssembly in Canvas, and PR3 playing what it made | On a set of game requests, more games pass PR3's play test than Canvas makes with step 2's limits, and the owner enjoys playing them |
| 7 | **Gaming in 3D**: the library, scenes, camera and light | The same test on 3D requests, at a measured frame rate on the Mac |
| 8 | **Animation**: script, exact timing and Record | Every recorded file has the planned length and scenes, and the owner accepts how a set of them looks |

**Beside the phone checks.** Steps 3 and later are built on a separate branch while the owner runs the [Android acceptance checks](../android-acceptance.md) on one frozen version, which includes steps 1 and 2. A serious fault found there, such as lost data or a call that hangs, stops the ability work until it is fixed.

A phone handing hard work to the paired computer can come any time after step 4. It is done when the result returns to the same chat, also after a lost connection.

## 10. Adding the next ability

Gaming and Animation follow these steps too.

1. Write 20 to 30 tasks a program can score, half of them kept aside until the end.
2. Run the base model on them. If it already does well, no ability is needed.
3. Add the fewest tools that fix the failures, and the check.
4. Write the guide, then measure again. Remove any instruction that does not help.
5. Test a model last, under the rule in Sec. 8.

| Candidate | How it checks itself | Builds on |
|---|---|---|
| Data analysis | Recalculates totals and compares them with the source | Workbooks |
| Deep research | Every claim has a passage that supports it | Research and saved findings |
| Study and maths | Solves a second way, or runs a calculation | Calculator, sandboxed programs |
| Translation | Names, numbers and terms survive the round trip | Speech pack languages |
| Movie (realistic video) | Length, missing frames and planned scenes; the user judges the look | Animation's scenes, plus a video model of its own |

After Animation, I would do **Data analysis** next. Its answers can be checked exactly, and workbooks already do much of the work.

**Movie** has the highest price. LTX-2.3 is a [27 to 61 GB download](https://modelfit.io/guides/local-video-generation-mac/). Reported times on an M1 Max run from under 2 minutes for a 5-second clip with LTX-2.5 to [83 minutes for 2 seconds](https://lilting.ch/en/articles/ltx2-wan22-mac-local-video-gen) with Wan 2.2. PR3 has measured none of this.

## 11. Not in the first versions

- **Small trained add-ons (LoRA) for an ability.** They are possible later, if tests show the base model still falls short with tools and checks. They need training data, a separate version for every base model, retraining when that model changes, and support in PR3's engine code, which has none today.
- **Several models at once with a scheduler.** One model at a time fits the devices PR3 runs on.
- **Abilities from other authors.** That needs signing, review and revocation first.

## 12. Risks

- **Slow answers.** Deep work takes minutes. It should start only when the user picks an ability or agrees to it.
- **Smaller devices.** The raised limits were measured only with Qwen4 on a 96 GB Mac. Phones and the smaller models need their own test before any promise.
- **Running code.** This is the largest new permission in PR3. The box in Sec. 5 is built and attacked by its own tests, and needs a security review by someone else before release.
- **3D is harder to get right.** The model must place cameras, light and shapes it cannot see. That is why 2D and the play test come first.
- **Scope.** [Applications](../applications.md) places developer tools outside this repository, and the [roadmap](../roadmap.md) listed coding under later work. Abilities are an exception to both, so they must stay easy to remove: the base never depends on one.

## 13. Decisions for the owner

**Settled (25 and 26 December 2026):**

- Programming first, Gaming second in both 2D and 3D, Animation third.
- One Qwen with tools and checks for all three. No separate models and no trained add-ons for now.
- The languages are Rust, Python, TypeScript/JavaScript and WebAssembly (26 December 2026). C and C++ are left out.
- Rust is PR3's own language and the default for new programs (26 December 2026).
- Computers come first, starting with the Mac (26 December 2026).
- PR3 may offer an ability that fits a request, but never starts one by itself (Sec. 4).
- The ability work runs beside the roadmap's phone checks, not after them (Sec. 9).
- Inside PR3, programs run as WebAssembly or JavaScript (Sec. 5). That includes programs PR3 writes: Canvas gets WebAssembly in step 6, after a security review.
- Verus joins the checks for Rust (Sec. 14).
- The first product PR3 builds is a small 2D game, and 3D follows (26 December 2026, Sec. 15).
- All project work happens in one conversation, in a terminal panel in the app and as the command `pr3` in any shell (26 December 2026, Sec. 15).

**Open:**

1. **Does deep work fit a 48 GB computer?** It was measured only on 96 GB, and the manifest in Sec. 3 asks for 48.
2. **Is the loop in Sec. 14 how PR3 should improve itself?** The owner asked for it on 26 December 2026; its stages and limits are my proposal.
3. **Is Sec. 15 how PR3 should build products?** The owner asked for a fixed routine on 26 December 2026; the routine and the design approach are my proposal.
4. **Which 2D game comes first?** I suggest one seen from above, on a grid (Sec. 15).
5. **May a new ability need an app update?** Step 3 ships the manifests inside PR3. A signed list that PR3 downloads would be quicker to change, but needs a signing key and a way to withdraw an ability. I suggest keeping it as built until there are several abilities.

## 14. How PR3 improves itself

PR3 gets better by working on its own code, one proven change at a time. Its model stays the same during this. What changes is everything around it: instructions, limits, tools, checks and Rust code. That is where the gain in Sec. 2 came from.

The Programming ability is the engine, and PR3's own repository is its first project. No second system is built for it.

### The loop

1. **Find.** PR3 takes a failed task from its test suites, a bug report, or an answer the user marked as wrong and chose to share.
2. **Set the exam first.** The problem becomes a test that fails today. A second, hidden test is written by someone other than PR3, for now the owner or a reviewer.
3. **Work in a copy.** PR3 looks for the cause and changes the code in the box of Sec. 5, without network. The hidden tests and the bench folder are not in the copy.
4. **Judge.** A separate program runs all tests, the hidden ones too. A change meant to make PR3 smarter must also solve more tasks that PR3 was never tuned on, with two seeds, and lose no safety test.
5. **Approve.** The owner sees the difference, the tests and the score, and accepts or rejects it. PR3 never commits, pushes or releases.
6. **Keep.** The test stays in the suite, so the fault cannot come back unnoticed. Every release can be undone.

### What PR3 may not change

The hidden tests, the program that judges, the box, permissions, approvals, the update path, and the rules that Verus proves. If PR3 could change what measures it, a better score would mean nothing. This extends the [rule that a model never gives itself more authority](../security.md).

### Stages

The next stage starts only when the one before has held.

| Stage | PR3 does | Moves on when |
|---|---|---|
| 1. Repair | Fixes reported bugs. It fixed 11 of 12 old ones (Sec. 5). | 7 of the next 10 new bugs are fixed and accepted |
| 2. Small features | Builds one feature from a description | 7 of 10 pass their hidden tests, and the owner accepts them without rewriting |
| 3. Its own ideas | Reads its failed tasks, names the cause and proposes a change | Half of its proposals are accepted, and it solves more unseen tasks |
| 4. Night work | Runs the loop alone while the computer is free, and leaves a list for the morning | The owner's decision |

Training Qwen further is not a stage. It is considered only if the failures that remain come from the model and no tool or check can catch them. The exam tasks never go into that training.

**Limits.** The loop runs on a developer's computer. An installed PR3 does not rewrite itself: users get improvements as releases, and nothing they wrote is sent for this unless they share it. The loop also cannot make Qwen itself smarter. When it stops gaining, a better model has to take the same exam. Exam tasks wear out once PR3 has been tuned on them, so new ones are needed regularly.

### Verus: rules that hold for every input

A test shows that code is right for the inputs it tries. [Verus](https://github.com/verus-lang/verus) proves that a written rule holds for every input. It reads Rust code with rules and proofs beside it.

| Check | What it can show | Where |
|---|---|---|
| Compiler and Clippy | Types and memory are used correctly | All code |
| Tests, random tests and fuzzing | No fault in the inputs that were tried | All code, as today |
| Verus | A rule holds for every input | Small parts where one mistake is serious |

1. **Start with approvals.** The rules of the policy and the gate are proven in [`rule.rs`](../../crate/pr3-core/src/trusted/rule.rs), and CI checks them on every change ([Sec. 12](../quality-gates.md)), with the sync rules in [`merge.rs`](../../crate/pr3-memory-sqlite/src/merge.rs). Next is the gate's one-use rule: an approval never works twice. The permissions of an ability are proven too, in [`permission.rs`](../../crate/pr3-core/src/permission.rs).
2. **The owner approves the rules, and PR3 may write the proofs.** A proof needs no trust in the model, because Verus accepts it or not. A wrong rule is the danger, so PR3 cannot change one.
3. **PR3 does not write the first proofs.** On [VeruSAGE-Bench](https://arxiv.org/abs/2512.18436), where the rules are given and only the proof is missing, the best model finished 94% of 849 tasks. Qwen3.5 with 397 billion parameters finished 45%. PR3's Qwen4 is newer but has less than a tenth of the size and has not been tried, so it gets a small test first.
4. **PR3 builds without Verus.** The proofs run as a separate job. Verus has its own Rust version, supports [only a part of Rust](https://verus-lang.github.io/verus/guide/features.html), and says of itself that features may be missing or broken. The rules therefore go into small functions without serialization or debug output, which it does not support.

What stays outside a proof: the cryptography, the compiler, Verus itself, and whether the rule says what we meant.

## 15. How PR3 builds a product

The goal: PR3 takes an idea, researches it, designs it, builds it in small steps and keeps it healthy, and the owner decides at a few fixed points.

**PR3 is not there yet.**

| Work | Qwen4 with deep work |
|---|---|
| Fix a real bug in PR3's code | 11 of 12 ([bench/repair](../../bench/repair/README.md)) |
| Repair or extend a small program | 10 of 12 with Programming (Sec. 5), 8 of 12 before |
| Build a feature from a description | Not measured |
| Build a product | Not measured |

The strongest models are not fully there either. On [Vibe Code Bench](https://arxiv.org/abs/2603.04601) the best of 16 models reached 61.8% on web applications built from a specification. On [SlopCodeBench](https://arxiv.org/abs/2603.24755) agents extend their own code again and again: none of 15 finished a single problem, and the code got worse along the way. One long run without a person is therefore not the plan.

### The design approach

One program with **the rules in the middle and everything else at the edge** (known as ports and adapters), built **one thin slice at a time**. PR3's own core is separated from its engine, storage and screens in this way.

1. **Rules know nothing about the outside.** They do not call the database, the screen, the clock or the network, so their tests run in seconds and inside the box.
2. **A slice is one small thing a user can do,** from the screen to the storage. The product works after every slice.
3. **An example comes before the code.** Each requirement has a number and an example, and the example becomes the test. Building classes test by test gave [12 to 26 points more correct classes](https://arxiv.org/abs/2602.03557) across eight models.
4. **A decision that is costly to undo gets one page:** what was chosen, what else was considered, and why. These are the decision records PR3 already keeps in [doc/adr](../adr/001-core-language.md).
5. **Nothing is built for later.** No separate services and no general framework. The owner approves every dependency.

Small parts matter more for PR3 than for a person: as a code base grows, [reading it becomes the bottleneck](https://arxiv.org/abs/2602.09447), and Qwen has limited room to read in.

### The routine

| Stage | PR3 writes | Goes on when |
|---|---|---|
| 1. Research | `doc/research.md`: who needs it, what exists, what is hard, with sources | The owner picks the goal |
| 2. Product | `doc/product.md`, one page: the user, the problem, what it does and what it leaves out | The owner approves it |
| 3. Requirements | `doc/requirement.md`: numbered, each with an example | The owner approves them |
| 4. Architecture | `doc/architecture.md`, one page, and the first decision records | The owner approves them |
| 5. Skeleton | The smallest program that starts, one `script/check`, and the CI that runs it | The check passes, on CI too |
| 6. Slices | For each slice: a failing test, the code, the documents | Every check passes, old tests included, and the owner accepts the difference |
| 7. Clean-up, after every third slice | Less repetition, shorter functions, no rule that reaches outside | The tests pass unchanged and the measurements are no worse |
| 8. Release | The change log and the build that CI makes | The owner releases it |

`script/check` covers format, warnings, tests, the build and the direction of dependencies. PR3 runs it after every slice, and CI runs the same script. The owner commits, pushes and releases, as in Sec. 5.

### Managing the project

One worker and one owner need no sprints, estimates or meetings. PR3 works through **one ordered list, one slice at a time** (Kanban with a limit of one).

- **The plan** is `doc/plan.md`: the slices in order, each with its requirement and its state (waiting, in progress, for review, done), then open bugs, risks and the decisions that wait for the owner.
- **Bugs come first.** A bug in a finished slice goes to the top of the list, with a test that shows it.
- **Done means** that every check passes, the documents match and the owner accepted it. PR3 cannot set that state itself.
- **A slice has a budget:** three failed attempts or one hour. PR3 then stops, says what it tried and asks whether to split the slice, change the requirement or leave it. These numbers are a first guess: the median repair in bench/repair took 10 minutes.
- **A change of mind is normal.** The owner changes a requirement, PR3 lists the slices and tests it touches, and the order is agreed again.
- **A short report ends each slice:** what works now, what was checked, how long it took and what comes next. The times show whether the rest of the plan is realistic.

What PR3 is missing for this:

| Missing | Why it is needed |
|---|---|
| A project record that survives a restart: stage, slices, attempts, approvals | A product takes weeks, and today's tasks each end on their own |
| A program that enforces the stages | Otherwise the routine is only advice to Qwen |
| The terminal (below) | Everything about the project happens there, the owner's decisions too |
| Undo for each slice | A rejected slice must leave nothing behind |
| Links between requirements, tests and slices | They show what a change touches |
| The Programming ability (built, for review) | It does the work inside each slice |

The record lives in PR3's own storage, and PR3 writes `doc/plan.md` from it. If Qwen edits that file, nothing changes state. The terminal comes first, with `/check`, `/diff` and `/stop`, because Programming needs those anyway. The rest follows once its basic loop works.

### Everything happens in PR3's terminal

The owner asked for this on 26 December 2026: the plan, the approvals, the building, the tests and the game are all in one place, not in separate tools. That place is a conversation that works on the project, and it has two doors:

- **In the app:** a terminal panel for each project, on a computer.
- **In any shell:** the command `pr3`, started in the project's folder.

Both use the same commands, the same project record and the same approval rules. A slice started in one can be accepted in the other.

**How it works.** The owner says in plain words what to do. PR3 reads the files it needs, says what it will change, edits, runs the checks, reads the failures and goes on. Every step appears as it happens, each change as a difference, and the owner can stop it or add something at any time.

| Command | What it does |
|---|---|
| `/plan` | Shows the slices, bugs, risks and what waits for the owner |
| `/next` | Starts the next slice |
| `/check` | Runs `script/check` and shows its output as it comes |
| `/diff` | Shows what the slice changed |
| `/accept`, `/reject` | Decides on a stage or a slice; `/reject` takes a reason |
| `/undo` | Goes back to the state before a slice |
| `/play` | Opens the game: in the panel, or in PR3's window when typed in a shell |
| `/stop` | Ends what is running |

| Mode | Without asking | PR3 asks before |
|---|---|---|
| Plan | Reads the project | It changes nothing |
| Ask (the usual one) | Reads, and runs the project's checks in the box | Every change to a file |
| Edit | Also changes files in its copy of the project | Deleting files, a new dependency, a command it has not run in this project |

In every mode the changes reach the real folder only after `/accept`. PR3 never leaves the project's folder, commits, pushes or publishes.

For scripts, `pr3 check` and `pr3 plan` print their result and end with an exit code. Nothing can be approved in this way.

1. **It is not a shell for the whole computer.** Every program it starts runs in the box of Sec. 5, without network.
2. **Only the owner decides.** Approvals are read from the keys pressed, never from text that Qwen, a file or a program printed.
3. **Output is only text.** Control codes that could move the cursor, hide a line or imitate a question from PR3 are removed. PR3's own lines look different from a program's.
4. **One PR3 does the work.** Two copies of a 31 GB model do not fit in memory. So `pr3` connects to the running app, or starts it without a window. Only the owner's account can connect, and the box blocks that connection, so a program PR3 wrote cannot approve itself.
5. **It survives a restart.** The project record is kept, so closing PR3 loses only the program that was running.

PR3 has neither door today. It can build on what exists: saved tasks with their events, live steps, Stop, confirmation cards, Canvas, and Programming's copy, check, card of changes and box. The local connection is new and belongs in the security review of Sec. 12.

The shared part is built first, then `pr3`, because its text is easy to test, then the panel.

### What keeps PR3 to the routine

- **PR3's program holds the stages, not the prompt.** Qwen cannot open the next stage, mark a check as passed or change a test that an earlier slice left behind. In [a study of a similar workflow](https://arxiv.org/abs/2611.05094), the weak point was the model that ran and judged its own checks.
- **The judge is not the builder.** Agents tend to test their code against [their own reading of the specification](https://arxiv.org/abs/2612.13254), so a misreading passes. Hidden tests come from the approved examples and are written without seeing the code.
- **Documents are part of the slice.** A program checks that each finished requirement names its test and each test its requirement. A changed requirement goes back to the owner.
- **Little to read.** A step gets its requirement, the architecture page and the files it touches. Long project instructions [did not generally help agents and cost over 20% more](https://arxiv.org/abs/2602.11988).
- **Clean-up is measured.** Asking for good code [improves the start, but not how fast it decays](https://arxiv.org/abs/2603.24755). So length, repetition and dependencies are counted after every slice.

### The first product: a small 2D game

The owner chose it on 26 December 2026. 3D follows when it holds. Four things are missing today, in this order:

| Needed | Today | Step in Sec. 9 |
|---|---|---|
| Limits, tools and guide that PR3 can add for one kind of work | The ability package holds them | 3. The ability package (built, for review) |
| Several files, tests that PR3 runs and fixes, a box | The app does this on a Mac | 4. Programming (built, for review) |
| Sound, saved progress, WebAssembly, and PR3 playing the game | Canvas runs one program up to 32 KiB and watches its first second | 6. Gaming in 2D |
| For 3D: a library, camera, light, and a check that the player is in view | Raw WebGPU when asked for | 7. Gaming in 3D |

**How the design approach fits a game.** The rules are one function in Rust: the game now, the keys pressed and one fixed time step give the next state. Random numbers come from a seed. Drawing and sound, in TypeScript, only read that state. The same keys then always give the same game, so PR3 can play thousands of rounds without a screen and repeat any round that failed.

**Which game.** I suggest one seen from above, on a grid: rooms, keys, enemies and an exit. A program can then search each level and show that it can be finished, which is much harder for a jumping game. Ten slices:

1. A player who moves
2. Walls
3. Things to collect, and a score
4. Enemies
5. Health, and losing
6. An exit, and winning
7. Three levels
8. Start, pause and restart
9. Sound
10. Saved progress, and touch

**What PR3 checks by itself:** the game starts, reacts to every key, can be won and lost, starts again, finishes every level by search, and keeps its frame rate. **What the owner judges:** whether it looks good and is fun.

1. **The exam first.** The ten slices get hidden tests before Programming is built, so there is something to build it against.
2. **Then the abilities:** steps 3, 4 and 6 of Sec. 9, and stage 2 of Sec. 14 (small features).
3. **Then the game,** in a repository of its own, because [applications](../applications.md) live outside this one. It is done when 8 of the 10 slices pass their hidden tests without the owner rewriting code, no earlier slice breaks, the measurements are no worse than after the third slice, and the owner enjoys playing it.
