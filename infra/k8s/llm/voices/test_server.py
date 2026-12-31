"""Служба голосов без моделей: чем ответит и как режет текст: `make test-voices`."""

import json
import threading
import unittest
import urllib.error
import urllib.request
from http.server import ThreadingHTTPServer

import numpy as np

import server


class Engine:
    group = "Проба"
    noncommercial = False
    rate = 48000
    voices = {"test": "Тест"}
    said = []

    def written(self, text):
        return text

    def say(self, text, voice):
        if "сломайся" in text:
            raise ValueError(text)
        self.said.append(text)
        return np.full(4800, 0.1, np.float32)


class Voices(unittest.TestCase):
    def setUp(self):
        server.ENGINES.append(Engine())
        self.addCleanup(server.ENGINES.pop)
        Engine.said.clear()
        http = ThreadingHTTPServer(("127.0.0.1", 0), server.Handler)
        threading.Thread(target=http.serve_forever, daemon=True).start()
        self.addCleanup(http.server_close)
        self.addCleanup(http.shutdown)
        self.url = f"http://127.0.0.1:{http.server_port}"

    def ask(self, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        try:
            with urllib.request.urlopen(self.url + path, data) as answer:
                return answer.status, answer.read()
        except urllib.error.HTTPError as refused:
            with refused:
                return refused.code, refused.read()

    def test_all_voices_are_listed_with_their_licence(self):
        _, body = self.ask("/v1/audio/voices")
        voices = {v["id"]: v for v in json.loads(body)["voices"]}
        self.assertEqual(len(voices), 44, "имена голосов не повторяются")
        self.assertTrue(voices["xenia"]["noncommercial"])
        self.assertFalse(voices["ru_ekaterina"]["noncommercial"])
        self.assertEqual(voices["F1"]["name"], "Женский 1")

    def test_voice_reads_every_paragraph(self):
        code, sound = self.ask("/v1/audio/speech", {"voice": "test", "input": "Готово.\n—\nВход починен. Смотри!"})
        self.assertEqual((code, Engine.said), (200, ["Готово.", "Вход починен. Смотри!"]))
        self.assertIn(sound[:2], (b"\xff\xfb", b"\xff\xf3", b"ID"), "это MP3")

    def test_refusals(self):
        speech = "/v1/audio/speech"
        for body, code in [
            ({"voice": "nobody", "input": "Готово"}, 404),
            ({"voice": "test"}, 400),
            ({"voice": "test", "input": "…"}, 400),
            ({"voice": "test", "input": "сломайся"}, 500),
        ]:
            with self.subTest(body), self.assertLogs() if code == 500 else self.subTest():
                self.assertEqual(self.ask(speech, body)[0], code)
        self.assertEqual(self.ask("/v1/models")[0], 404)

    def test_long_text_is_read_whole_in_parts(self):
        sentence = "Слово за словом. "
        for text in (sentence * 100, "слово " * 300, "а" * 1200):
            parts = list(server.phrases(text))
            self.assertGreater(len(parts), 1)
            self.assertLessEqual(max(map(len, parts)), server.PHRASE)
            self.assertEqual("".join(parts).replace(" ", ""), text.replace(" ", ""))


if __name__ == "__main__":
    unittest.main()
