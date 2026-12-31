"""Локальные русские голоса для озвучки ответов (`make speech-up`).

    GET  /v1/audio/voices   какие есть: {"voices": [{id, name, group, noncommercial}]}
    POST /v1/audio/speech   {"voice", "input"} → MP3; остальные поля OpenAI не нужны

Движков три, каждый грузится в память при первой фразе своим голосом:
`Silero` — ударения, омографы и вопросы сам, но модель только для некоммерческого
использования; `Silero СНГ` — та же основа под MIT, ударения ставит silero-stress;
`Supertonic` — раз в десять медленнее, зато сам читает числа и латиницу.
"""

import io
import json
import logging
import re
import threading
import time
from functools import cached_property
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np
import soundfile

from words import in_words

MODELS = "/models"
THREADS = 4
# Сколько букв читаем за раз: длиннее Silero не берёт, короче — рвётся интонация.
PHRASE = 500
# Пауза между абзацами, секунды.
PAUSE = 0.3


class Silero:
    group = "Silero"
    noncommercial = True
    rate = 48000
    file = "v5_6_ru.pt"
    voices = {"xenia": "Ксения", "kseniya": "Ксюша", "baya": "Байя", "aidar": "Айдар", "eugene": "Евгений"}

    @cached_property
    def model(self):
        import torch
        from torch.package import PackageImporter

        torch.set_num_threads(THREADS)
        model = PackageImporter(f"{MODELS}/{self.file}").load_pickle("tts_models", "model")
        model.to(torch.device("cpu"))
        return model

    def written(self, text):
        return in_words(text)

    def say(self, text, voice):
        return self.model.apply_tts(text=text, speaker=voice, sample_rate=self.rate).numpy()


class SileroCis(Silero):
    group = "Silero СНГ"
    noncommercial = False
    file = "v5_cis_base.pt"
    voices = {
        "ru_ekaterina": "Екатерина", "ru_vika": "Вика", "ru_oksana": "Оксана", "ru_karina": "Карина",
        "ru_zinaida": "Зинаида", "ru_albina": "Альбина", "ru_alfia": "Альфия", "ru_alfia2": "Альфия 2",
        "ru_aigul": "Айгуль", "ru_ramilia": "Рамиля", "ru_miyau": "Мияу", "ru_saida": "Саида",
        "ru_zara": "Зара", "ru_nurgul": "Нургуль", "ru_zhadyra": "Жадыра", "ru_zhazira": "Жазира",
        "ru_kermen": "Кермен", "ru_onaoy": "Онаой", "ru_sibday": "Сибдай", "ru_alexandr": "Александр",
        "ru_dmitriy": "Дмитрий", "ru_igor": "Игорь", "ru_roman": "Роман", "ru_bogdan": "Богдан",
        "ru_eduard": "Эдуард", "ru_marat": "Марат", "ru_gamat": "Гамат", "ru_kejilgan": "Кежилган",
        "ru_safarhuja": "Сафархуджа",
    }  # fmt: skip

    @cached_property
    def accents(self):
        from silero_stress import load_accentor

        return load_accentor()

    def written(self, text):
        return self.accents(in_words(text))


class Supertonic:
    group = "Supertonic"
    noncommercial = False
    rate = 44100
    voices = {f"{sex}{n}": f"{name} {n}" for sex, name in (("F", "Женский"), ("M", "Мужской")) for n in range(1, 6)}

    @cached_property
    def model(self):
        from supertonic import TTS

        # Без предела он занимает все ядра узла и из-за этого вдесятеро медленнее.
        return TTS(auto_download=False, intra_op_num_threads=THREADS, inter_op_num_threads=1)

    def written(self, text):
        return text

    def say(self, text, voice):
        sound, _ = self.model.synthesize(text, self.model.get_voice_style(voice_name=voice), lang="ru")
        return sound.squeeze()


ENGINES = [Silero(), Supertonic(), SileroCis()]
VOICES = [
    {"id": id, "name": name, "group": e.group, "noncommercial": e.noncommercial}
    for e in ENGINES
    for id, name in e.voices.items()
]
# Фразы — по одной: вдвоём они только мешали бы друг другу.
BUSY = threading.Lock()


def phrases(text, limit=PHRASE):
    """Абзац — частями не длиннее `limit` букв: по предложениям, а длинное — по словам."""
    part = ""
    for sentence in re.findall(r"\S.*?(?:[.!?…]+(?=\s|$)|$)", text):
        for piece in [sentence] if len(sentence) <= limit else re.findall(rf"\S.{{0,{limit - 1}}}(?=\s|$)|\S{{1,{limit}}}", sentence):
            if part and len(part) + len(piece) >= limit:
                yield part
                part = ""
            part = f"{part} {piece}".strip()
    if part:
        yield part


def speak(engine, voice, text):
    """MP3 с `text`; читать нечего — None."""
    sounds = []
    for paragraph in text.splitlines():
        for phrase in phrases(engine.written(paragraph)):
            # Без единой буквы модель падает.
            if re.search(r"\w", phrase):
                sounds.append(engine.say(phrase, voice))
        sounds.append(np.zeros(int(engine.rate * PAUSE), np.float32))
    sound = np.concatenate(sounds or [np.zeros(0, np.float32)])
    peak = np.abs(sound).max(initial=0)
    if peak == 0:
        return None
    mp3 = io.BytesIO()
    # Громкость у всех голосов одна: иначе громкий кажется лучше.
    soundfile.write(mp3, sound * (0.9 / peak), engine.rate, format="MP3")
    return mp3.getvalue()


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/health":
            return self.answer(200, {})
        if self.path == "/v1/audio/voices":
            return self.answer(200, {"voices": VOICES})
        self.answer(404, {"error": "no such path"})

    def do_POST(self):
        if self.path != "/v1/audio/speech":
            return self.answer(404, {"error": "no such path"})
        try:
            asked = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))))
            voice, text = asked["voice"], str(asked["input"])
        except (ValueError, KeyError, TypeError):
            return self.answer(400, {"error": "voice and input are required"})
        engine = next((e for e in ENGINES if voice in e.voices), None)
        if engine is None:
            return self.answer(404, {"error": "no such voice"})
        started = time.monotonic()
        try:
            with BUSY:
                sound = speak(engine, voice, text)
        except Exception:
            logging.exception("голос %s не прочитал %d букв", voice, len(text))
            return self.answer(500, {"error": "synthesis failed"})
        if sound is None:
            return self.answer(400, {"error": "nothing to read"})
        # Текст — из чата, в лог он не идёт.
        logging.info("%s: %d букв за %.1f с", voice, len(text), time.monotonic() - started)
        self.answer(200, sound, "audio/mpeg")

    def answer(self, code, body, kind="application/json"):
        body = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        """Проверки готовности лог не засоряют."""


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    ThreadingHTTPServer(("", 8000), Handler).serve_forever()
