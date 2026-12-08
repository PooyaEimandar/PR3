"""Replay natural chat turns through the real model and an offline search provider."""

import json
import os
from pathlib import Path
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[2]
BRIDGE = ROOT / "target" / "debug" / ("research_bridge.exe" if os.name == "nt" else "research_bridge")
MODEL = os.environ.get("PR3_ROUTING_MODEL", ROOT / "model" / "Qwen3.5-4B-Q4_K_M.gguf")
SEED = int(os.environ.get("PR3_ROUTING_SEED", "1"))
GAMING = [
    ("Rendering on the server", "A remote server runs the game and encodes its frames as a video stream."),
    ("Input on the client", "The client displays the stream and sends controller input back to the server."),
]
PLANS = [
    ("Cedar and Pine", "طرح سرو روزانه پنج سفر ارائه می‌دهد. طرح کاج روزانه سه سفر ارائه می‌دهد.")
]
SNIPPET = "Discard this search preview."


class SearchRouting(unittest.TestCase):
    def replay(self, question, pages=(), web=True, documents=()):
        case = {
            "topic": question,
            "online": web,
            "documents": list(documents),
            "pages": [
                {"title": title, "text": body, "url": f"https://fixture.example/{i}", "snippet": SNIPPET}
                for i, (title, body) in enumerate(pages)
            ],
        }
        commands = [
            {"op": "init", "side": "pr3", "model": str(MODEL), "seed": SEED, "case": case},
            {"op": "run", "question": question, "research_controls": {"web": web}},
            {"op": "evidence"},
        ]
        result = subprocess.run(
            [BRIDGE], input="".join(json.dumps(cmd) + "\n" for cmd in commands),
            text=True, encoding="utf-8", capture_output=True, timeout=180,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-3000:])
        ready, turn, evidence = map(json.loads, result.stdout.splitlines())
        self.assertTrue(ready.get("ready"), ready)
        self.assertIsNone(turn.get("error"), turn)
        self.assertTrue(turn["answer"].strip(), turn["events"])
        return turn, evidence["network"]

    def test_public_questions_retrieve_and_answer(self):
        for question, pages in [
            ("تفاوت طرح سرو و طرح کاج چیست؟", PLANS),
            ("بازی ابری چگونه کار می‌کند؟", GAMING),
            ("How does cloud gaming work?", GAMING),
            ("Walk me through the difference between the Cedar and Pine plans", PLANS),
        ]:
            with self.subTest(question=question):
                turn, network = self.replay(question, pages)
                self.assertEqual([n["topic"] for n in network if n["kind"] == "search"], [question])
                self.assertTrue(any(n["kind"] == "fetch" for n in network), network)
                calls = [e["name"] for e in turn["events"] if e["type"] == "tool" and e["success"]]
                for tool in ("research_sources", "read_research_source", "answer_research"):
                    self.assertIn(tool, calls)
                answer = turn["answer"]
                self.assertIn("\nAnswer: ", answer)
                self.assertIn("[research:", answer)
                self.assertNotIn(SNIPPET, answer)
                quotes = [line[2:] for line in answer.splitlines() if line.startswith("> ")]
                self.assertTrue(quotes, answer)
                for quote in quotes:
                    self.assertTrue(any(quote in body for _, body in pages), quote)

    def test_local_questions_and_web_off(self):
        for question, web in [
            ("What did I tell you about my appointment?", True),
            ("این جمله رو به انگلیسی ترجمه کن: من به خانه برگشتم", True),
            ("بازی ابری چگونه کار می‌کند؟", False),
        ]:
            with self.subTest(question=question):
                _, network = self.replay(question, web=web)
                self.assertEqual(network, [])

    def test_saved_document_with_web_enabled(self):
        question = "از روی یادداشت ذخیره‌شده‌ام بگو شناسهٔ رزرو من چه بود؟"
        documents = [{"name": "رزرو.txt", "text": "شناسهٔ رزرو من سدر-۷۲ است."}]
        turn, network = self.replay(question, documents=documents)
        self.assertEqual(network, [])
        self.assertIn("سدر-۷۲", turn["answer"])
        self.assertIn("[document:", turn["answer"])


# What the owner says on a call (6 December 2026) after PR3 called Ryan its sibling.
CORRECTION = "You are not sibling of Ryan. Ryan Eimandar is the son of Pooya Eimandar, your creator."
RESEARCH = ("research_sources", "read_research_source", "answer_research")


class OwnerStatements(unittest.TestCase):
    """The owner's account of their life and of PR3 is kept, never researched."""

    def conversation(self, turns, web):
        case = {"topic": turns[0], "online": web, "documents": [], "pages": [], "memory": True}
        commands = [{"op": "init", "side": "pr3", "model": str(MODEL), "seed": SEED, "case": case}]
        commands += [{"op": "run", "question": t, "research_controls": {"web": web}} for t in turns]
        commands += [{"op": "memories"}, {"op": "evidence"}]
        result = subprocess.run(
            [BRIDGE], input="".join(json.dumps(cmd) + "\n" for cmd in commands),
            text=True, encoding="utf-8", capture_output=True, timeout=180 * len(turns),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-3000:])
        ready, *replies, memories, evidence = map(json.loads, result.stdout.splitlines())
        self.assertTrue(ready.get("ready"), ready)
        for turn in replies:
            self.assertIsNone(turn.get("error"), turn)
            self.assertTrue(turn["answer"].strip(), turn["events"])
        return replies, memories, evidence["network"]

    def assert_kept(self, turn, memories, *words):
        tools = [e["name"] for e in turn["events"] if e["type"] == "tool"]
        self.assertFalse(set(tools) & set(RESEARCH), turn["events"])
        self.assertIn("remember", tools, turn["events"])
        self.assertNotIn("cannot verify", turn["answer"].lower())
        kept = [m for m in memories if m["status"] == "Confirmed"
                and all(w in m["text"].lower() for w in words)]
        self.assertTrue(kept, memories)

    def test_a_correction_is_kept_with_web_off_and_on(self):
        for web in (False, True):
            with self.subTest(web=web):
                (turn,), memories, network = self.conversation([CORRECTION], web)
                self.assertEqual(network, [])
                self.assert_kept(turn, memories, "ryan", "son")

    def test_what_pr3_learned_answers_the_next_questions(self):
        turns = [CORRECTION, "Who is Ryan Eimandar?", "Who made you?"]
        (told, ryan, maker), memories, network = self.conversation(turns, False)
        self.assertEqual(network, [])
        self.assert_kept(told, memories, "ryan", "son")
        self.assertIn("son", ryan["answer"].lower())
        self.assertIn("pooya", maker["answer"].lower())


class EarlierFindings(unittest.TestCase):
    """A later task cites what earlier research checked, with its date (docs RFC-003)."""

    PERSON = "Who is Mira Vale?"
    PAGE = ("Mira Vale is a Canadian cartographer who restores historical sea charts "
            "for the Halifax Maritime Archive.")

    def test_a_later_task_cites_the_earlier_finding_and_a_namesake_gets_none(self):
        case = {
            "topic": self.PERSON, "online": True, "documents": [], "memory": True,
            "pages": [{"title": "Mira Vale", "text": self.PAGE,
                       "url": "https://fixture.example/mira-vale", "snippet": SNIPPET}],
        }
        asks = [(self.PERSON, True), (self.PERSON, False), ("Who is Mira Lane?", False)]
        commands = [{"op": "init", "side": "pr3", "model": str(MODEL), "seed": SEED, "case": case}]
        for question, web in asks:
            commands += [{"op": "new_task"},
                         {"op": "run", "question": question, "research_controls": {"web": web}},
                         {"op": "findings"}]
        commands += [{"op": "evidence"}]
        result = subprocess.run(
            [BRIDGE], input="".join(json.dumps(cmd) + "\n" for cmd in commands),
            text=True, encoding="utf-8", capture_output=True, timeout=180 * len(asks),
        )
        self.assertEqual(result.returncode, 0, result.stderr[-3000:])
        ready, *rest, evidence = map(json.loads, result.stdout.splitlines())
        self.assertTrue(ready.get("ready"), ready)
        (_, first, kept), (_, again, _), (_, namesake, _) = (rest[i:i + 3] for i in range(0, 9, 3))
        for turn in (first, again, namesake):
            self.assertIsNone(turn.get("error"), turn)
            self.assertTrue(turn["answer"].strip(), turn["events"])
        # The first task read the page and kept what it checked.
        self.assertIn("cartographer", first["answer"].lower())
        self.assertTrue(any("cartographer" in f["quote"] for f in kept), kept)
        # With the web off, a new task cites it with the date its page was saved.
        self.assertIn("cartographer", again["answer"].lower())
        self.assertIn("earlier research, page saved", again["answer"])
        searches = [n for n in evidence["network"] if n["kind"] == "search"]
        self.assertEqual([n["topic"] for n in searches], [self.PERSON])
        # A namesake is offered nothing about her.
        offered = [e["output"] for e in namesake["events"]
                   if e["type"] == "tool" and e["name"] == "research_sources"]
        self.assertFalse(any("earlier_findings" in o for o in offered), offered)
        self.assertNotIn("cartographer", namesake["answer"].lower())


if __name__ == "__main__":
    unittest.main(verbosity=2)
