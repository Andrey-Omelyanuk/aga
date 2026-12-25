"""Тесты монтажа: отрезки делает сам ffmpeg, готовый ролик меряем им же.

    python3 -m unittest
"""

import glob
import json
import os
import re
import subprocess
import tempfile
import unittest
from unittest import mock

import montage

WIDTH, HEIGHT = 270, 480
RED, GREEN, BLUE = (253, 0, 0), (0, 127, 0), (0, 0, 254)


def ffmpeg(*args):
    done = subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-y", *args], capture_output=True)
    assert done.returncode == 0, done.stderr.decode()
    return done.stdout


class Montage(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = folder.name

    def path(self, name):
        return os.path.join(self.folder, name)

    def clip(self, name, *colors, size="320x180", length=1, sound="sine=440"):
        """Отрезок: каждый цвет — по `length` секунд, звук — на всю длину."""
        inputs = [arg for c in colors for arg in ("-f", "lavfi", "-i", f"color={c}:s={size}:r=30:d={length}")]
        join = "".join(f"[{i}]" for i in range(len(colors))) + f"concat=n={len(colors)}[v]"
        audio = []
        if sound:
            inputs += ["-f", "lavfi", "-i", sound]
            audio = ["-map", f"{len(colors)}:a", "-t", str(length * len(colors))]
        ffmpeg(*inputs, "-filter_complex", join, "-map", "[v]", *audio, "-pix_fmt", "yuv420p", self.path(name))
        return self.path(name)

    def plan(self, *clips, **rest):
        path = self.path("plan.json")
        with open(path, "w", encoding="utf-8") as file:
            json.dump({"size": f"{WIDTH}x{HEIGHT}", **rest, "clips": list(clips)}, file)
        return path

    def build(self, *clips, **rest):
        out = self.path("ready.mp4")
        montage.build(self.plan(*clips, **rest), out)
        return out

    def frame(self, video, at):
        """Кадр ролика: функция (x, y) → цвет."""
        raw = ffmpeg("-ss", str(at), "-i", video, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-")
        self.assertEqual(len(raw), WIDTH * HEIGHT * 3)
        return lambda x, y: tuple(raw[(y * WIDTH + x) * 3 : (y * WIDTH + x) * 3 + 3])

    def hear(self, *lines):
        """Команда aga, которая на любой звук отвечает `lines`; возвращает длины присланного."""
        with open(self.path("aga"), "w", encoding="utf-8") as file:
            file.write(
                "#!/bin/sh\nset -e\n[ $1 = transcribe ]\n"
                f"ffprobe -v error -show_entries format=duration -of csv=p=0 \"$2\" >> {self.folder}/heard\n"
                f"cat <<'EOF'\n{''.join(line + chr(10) for line in lines)}EOF\n"
            )
        os.chmod(self.path("aga"), 0o755)
        path = mock.patch.dict(os.environ, {"PATH": f"{self.folder}:{os.environ['PATH']}"})
        path.start()
        self.addCleanup(path.stop)

        def heard():
            if not os.path.exists(self.path("heard")):
                return []
            with open(self.path("heard"), encoding="utf-8") as file:
                return [float(line) for line in file]

        return heard

    def assertColor(self, got, expected):
        self.assertTrue(all(abs(a - b) < 30 for a, b in zip(got, expected)), f"{got}, а не {expected}")

    def white(self, video, at):
        """Где в кадре белое (подпись): x и y всех таких точек."""
        pixel = self.frame(video, at)
        return [(x, y) for y in range(HEIGHT) for x in range(WIDTH) if min(pixel(x, y)) > 200]

    def test_info_shows_length_frame_sound_pauses_and_cuts(self):
        beep = "aevalsrc='if(between(t,1,2),0,0.3*sin(2764*t))'"
        got = montage.info(self.clip("a.mp4", "red", "blue", length=1.5, sound=beep))
        self.assertIn("длина 0:03.0, кадр 320x180 (горизонтальный), 30 к/с, звук есть", got)
        self.assertRegex(got, r"паузы: 0:01\.0–0:0(2\.0|1\.9)\n")
        self.assertIn("смены кадра: 0:01.5", got)
        self.assertIn("без звука", montage.info(self.clip("b.mp4", "red", sound=None)))

    def test_vertical_phone_video_is_shown_and_built_vertical(self):
        lying = self.clip("lying.mp4", "red")
        ffmpeg("-display_rotation", "90", "-i", lying, "-c", "copy", self.path("phone.mp4"))
        self.assertIn("кадр 180x320 (вертикальный)", montage.info(self.path("phone.mp4")))
        # Лёг бы набок — сверху и снизу были бы размытые поля.
        pixel = self.frame(self.build({"file": self.path("phone.mp4")}), 0.5)
        self.assertColor(pixel(WIDTH // 2, 4), RED)
        self.assertColor(pixel(WIDTH // 2, HEIGHT - 5), RED)

    def test_video_consists_of_plan_clips_in_plan_order(self):
        a, b = self.clip("a.mp4", "red"), self.clip("b.mp4", "green")
        video = self.build({"file": b}, {"file": a}, {"file": b})
        for at, color in ((0.5, GREEN), (1.5, RED), (2.5, GREEN)):
            self.assertColor(self.frame(video, at)(WIDTH // 2, HEIGHT // 2), color)

    def test_only_time_named_in_plan_gets_into_video(self):
        source = self.clip("a.mp4", "red", "green", "blue")
        video = self.build({"file": source, "from": "0:01", "to": 2}, {"file": source, "from": 2.5})
        self.assertAlmostEqual(montage.probe(video)["length"], 1.5, delta=0.07)
        for at, color in ((0.02, GREEN), (0.95, GREEN), (1.05, BLUE), (1.45, BLUE)):
            self.assertColor(self.frame(video, at)(WIDTH // 2, HEIGHT // 2), color)

    def test_clips_of_different_frame_size_become_one_without_cropping(self):
        # Края отрезка другого цвета: обрезали бы картинку — их не осталось бы.
        wide, tall = self.path("wide.mp4"), self.clip("tall.mp4", "green", size="180x400")
        edges = "drawbox=w=20:c=blue:t=fill,drawbox=x=300:w=20:c=blue:t=fill"
        ffmpeg("-i", self.clip("plain.mp4", "red"), "-vf", edges, wide)
        video = self.build({"file": wide}, {"file": tall})
        about = montage.probe(video)
        self.assertEqual((about["width"], about["height"]), (WIDTH, HEIGHT))
        first, second = self.frame(video, 0.5), self.frame(video, 1.5)
        self.assertColor(first(4, HEIGHT // 2), BLUE)
        self.assertColor(first(WIDTH // 2, HEIGHT // 2), RED)
        self.assertColor(first(WIDTH - 5, HEIGHT // 2), BLUE)
        self.assertColor(second(WIDTH // 2, 4), GREEN)
        self.assertColor(second(WIDTH // 2, HEIGHT - 5), GREEN)

    def test_clip_marked_fill_takes_whole_frame(self):
        source = self.clip("a.mp4", "red")
        plain = self.frame(self.build({"file": source}), 0.5)
        self.assertNotEqual(plain(WIDTH // 2, 5), plain(WIDTH // 2, HEIGHT // 2))
        filled = self.frame(self.build({"file": source, "fill": True}), 0.5)
        for x, y in ((3, 3), (WIDTH - 4, HEIGHT - 4), (WIDTH // 2, 5)):
            self.assertColor(filled(x, y), RED)

    def test_frame_is_exactly_the_planned_size(self):
        # Неквадратный пиксель плеер растянул бы: 480 строк стали бы 481.
        source = self.clip("a.mp4", "red", size="302x434")
        for fill in (True, False):
            video = self.build({"file": source, "fill": fill})
            stream = json.loads(montage.run("ffprobe", "-v", "error", "-show_streams", "-of", "json", video).stdout)["streams"][0]
            self.assertEqual((stream["width"], stream["height"]), (WIDTH, HEIGHT))
            self.assertIn(stream.get("sample_aspect_ratio", "1:1"), ("1:1", "0:1"), fill)

    def test_clip_without_sound_goes_in_silent(self):
        loud, mute = self.clip("a.mp4", "red"), self.clip("b.mp4", "green", sound=None)
        video = self.build({"file": loud}, {"file": mute}, {"file": loud, "mute": True}, {"file": loud})
        self.assertAlmostEqual(montage.probe(video)["length"], 4, delta=0.07)
        self.assertIsNone(montage.loudness(video, 1.1, 1.8))
        self.assertIsNotNone(montage.loudness(video, 3.1, 0.8))

    def test_quiet_and_loud_clips_sound_equally_loud(self):
        quiet = self.clip("a.mp4", "red", length=2, sound="sine=440,volume=-12dB")
        loud = self.clip("b.mp4", "green", length=2, sound="sine=440,volume=15dB")
        before = montage.loudness(loud) - montage.loudness(quiet)
        self.assertGreater(before, 12)
        video = self.build({"file": quiet}, {"file": loud})
        first, second = montage.loudness(video, 0.1, 1.8), montage.loudness(video, 2.1, 1.8)
        self.assertAlmostEqual(first, second, delta=1)
        self.assertAlmostEqual(first, montage.LOUDNESS, delta=1.5)

    def test_text_is_seen_only_on_its_clip(self):
        source = self.clip("a.mp4", "red")
        video = self.build({"file": source}, {"file": source, "text": "Кофе: {дома}, 100%"}, {"file": source})
        self.assertEqual([bool(self.white(video, at)) for at in (0.95, 1.05, 1.95, 2.05)], [False, True, True, False])

    def test_long_text_wraps_and_stays_inside_frame(self):
        source = self.clip("a.mp4", "red")
        tall = lambda points: max(y for _, y in points) - min(y for _, y in points)
        one = self.white(self.build({"file": source, "text": "Воду"}), 0.5)
        long = "Воду снимаем с огня до кипения, иначе кофе горчит, и никакой сахар его уже не спасёт"
        # Слово не переносится: длинное целиком влезает в строку.
        for text in (long, "Высококвалифицированнейшими руками"):
            points = self.white(self.build({"file": source, "text": text}), 0.5)
            self.assertGreater(min(x for x, _ in points), WIDTH * 0.05, text)
            self.assertLess(max(x for x, _ in points), WIDTH * 0.95, text)
            self.assertGreater(min(y for _, y in points), HEIGHT * 0.3, text)
            if text == long:
                self.assertGreater(tall(points), tall(one) * 3)

    def test_music_plays_to_the_end_and_quieter_than_speech(self):
        speech = self.clip("a.mp4", "red", length=3)
        silent = self.clip("b.mp4", "green", length=4, sound=None)
        # Музыка короче ролика и громче речи.
        ffmpeg("-f", "lavfi", "-i", "sine=880:d=2,volume=15dB", self.path("m.wav"))
        video = self.build({"file": speech}, {"file": silent}, music={"file": self.path("m.wav"), "under": 12})
        self.assertAlmostEqual(montage.probe(video)["length"], 7, delta=0.07)
        talk, alone = montage.loudness(video, 0.2, 2.5), montage.loudness(video, 3.2, 2)
        self.assertAlmostEqual(talk - alone, 12, delta=1.5)
        self.assertIsNotNone(montage.loudness(video, 6, 0.6))
        # Речи нет — музыка звучит в полную громкость.
        video = self.build({"file": silent}, music={"file": self.path("m.wav")})
        self.assertAlmostEqual(montage.loudness(video, 0, 2), montage.LOUDNESS, delta=1.5)

    def test_timeline_tells_which_clip_plays_when(self):
        source = self.clip("a.mp4", "red", length=3)
        plan = self.plan({"file": source, "to": 2, "scene": 1}, {"file": source, "from": 1, "scene": "2", "text": "Раз"})
        lines = montage.timeline(montage.read_plan(plan)).splitlines()
        self.assertTrue(lines[0].startswith("0:00.0–0:02.0  кусок 1, сцена 1: "), lines)
        self.assertTrue(lines[1].startswith("0:02.0–0:04.0  кусок 2, сцена 2: "), lines)
        self.assertTrue(lines[1].endswith("с 0:01.0 до 0:03.0 — «Раз»"), lines)
        self.assertEqual(lines[2], "длина ролика 0:04.0")

    def test_speech_shows_phrases_with_time(self):
        self.hear("0.54 0.91 Привет,", "0.95 1.32 я", "1.32 1.70 Лена.", "1.72 2.00 Варим", "2.10 2.44 кофе")
        got = montage.speech(self.clip("a.mp4", "red", length=3)).splitlines()
        # «Варим» — после точки, хотя паузы нет.
        self.assertEqual(got[1:], ["  0:00.5–0:01.7  Привет, я Лена.", "  0:01.7–0:02.4  Варим кофе"])

    def test_pause_starts_new_phrase(self):
        self.hear("0.10 0.50 Берём", "0.60 0.90 турку", "1.40 1.90 нет", "2.00 2.40 джезву")
        got = montage.speech(self.clip("a.mp4", "red", length=3)).splitlines()
        self.assertEqual(got[1:], ["  0:00.1–0:00.9  Берём турку", "  0:01.4–0:02.4  нет джезву"])

    def test_long_phrase_is_divided_by_its_widest_gap(self):
        # Десять слов подряд по секунде; промежуток заметен только перед седьмым.
        spoken = [[at + (0.2 if at >= 6 else 0), at + 1, f"с{at}"] for at in range(10)]
        self.assertEqual([text for *_, text in montage.phrases(spoken)], ["с0 с1 с2 с3 с4 с5", "с6 с7 с8 с9"])
        # Промежутков нет вовсе — пополам, а не по слову с края.
        even = [[at, at + 1, f"с{at}"] for at in range(10)]
        self.assertEqual([len(text.split()) for *_, text in montage.phrases(even)], [5, 5])

    def test_clip_is_transcribed_once_until_it_changes(self):
        heard = self.hear("0.10 0.50 Раз")
        source = self.clip("a.mp4", "red")
        first = montage.speech(source)
        self.assertEqual(montage.speech(source), first)
        self.assertEqual(len(heard()), 1)
        # Маска `clips/*` расшифровку за отрезок не примет.
        self.assertEqual(glob.glob(self.path("a.mp4*")), [source])
        self.hear("0.10 0.50 Два")
        self.clip("a.mp4", "green")
        self.assertIn("Два", montage.speech(source))
        self.assertEqual(len(heard()), 2)

    def test_clip_without_sound_has_no_speech_and_is_not_sent(self):
        heard = self.hear("0.10 0.50 Раз")
        self.assertIn("речи нет", montage.speech(self.clip("a.mp4", "red", sound=None)))
        self.assertEqual(heard(), [])

    def test_long_clip_is_transcribed_in_parts_with_right_time(self):
        heard = self.hear("0.20 0.60 Раз")
        # Тишина — с 2,5 до 3,5 секунды: часть кончается посреди неё.
        beep = "aevalsrc='if(between(t,2.5,3.5),0,0.3*sin(2764*t))'"
        source = self.clip("a.mp4", "red", length=7, sound=beep)
        with mock.patch.object(montage, "MAX_SPEECH", 4):
            got = montage.speech(source).splitlines()[1:]
        self.assertEqual(len(heard()), 2)
        for length, expected in zip(heard(), (3, 4)):
            self.assertAlmostEqual(length, expected, delta=0.15)
        self.assertEqual(got[0], "  0:00.2–0:00.6  Раз")
        self.assertRegex(got[1], r"  0:03\.[12]–0:03\.[67]  Раз")

    def test_refused_transcription_shows_reason(self):
        self.hear()
        with open(self.path("aga"), "w", encoding="utf-8") as file:
            file.write("#!/bin/sh\necho 'aga: распознавание речи не настроено' >&2\nexit 1\n")
        source = self.clip("a.mp4", "red")
        with self.assertRaises(montage.PlanError) as failed:
            montage.speech(source)
        self.assertEqual(str(failed.exception), "aga: распознавание речи не настроено")
        # Отказ — не расшифровка: монтаж от него не зависит.
        self.assertIn("речь не расшифрована", montage.timeline(montage.read_plan(self.plan({"file": source}))))

    def test_timeline_tells_what_is_said_in_each_clip(self):
        self.hear("0.10 0.50 Берём", "0.60 0.90 турку", "1.40 1.90 джезву")
        a, b = self.clip("a.mp4", "red", length=3), self.clip("b.mp4", "green", length=3)
        plan = self.plan({"file": a, "to": 1.2}, {"file": a, "from": 1.2}, {"file": a, "mute": True}, {"file": b})
        got = montage.timeline(montage.read_plan(plan))
        self.assertIn(f"речь не расшифрована: python3 montage.py speech {a} {b}", got)
        montage.speech(a)
        lines = montage.timeline(montage.read_plan(plan)).splitlines()
        self.assertEqual(lines[1], "    говорят: Берём турку")
        self.assertEqual(lines[3], "    говорят: джезву")
        self.assertEqual(sum("говорят" in line for line in lines), 2)
        self.assertEqual(lines[-1], f"речь не расшифрована: python3 montage.py speech {b}")

    def test_timeline_names_word_torn_by_clip(self):
        self.hear("0.10 0.50 Берём", "0.60 1.10 турку", "1.40 1.90 джезву")
        source = self.clip("a.mp4", "red", length=3)
        montage.speech(source)
        # У самого края слова резать можно: распознавание ошибается на столько же.
        plan = self.plan({"file": source, "from": 0.15, "to": 0.8}, {"file": source, "from": 1.2, "to": 1.85})
        notes = montage.timeline(montage.read_plan(plan)).split("длина ролика")[1].splitlines()[1:]
        self.assertEqual(notes, ["кусок 1 обрывает «турку» (0:00.6–0:01.1): сдвинь from или to"])

    def test_plan_with_errors_is_not_built_and_shows_all_of_them(self):
        good = self.clip("a.mp4", "red")
        with open(self.path("note.txt"), "w") as file:
            file.write("не видео")
        with self.assertRaises(montage.PlanError) as failed:
            self.build(
                {"file": self.path("нет.mp4")},
                {"file": good, "to": "0:09"},
                {"file": good, "from": "скоро"},
                {"file": good, "from": 0.5, "to": 0.5},
                {"file": good, "txt": "опечатка"},
                {"file": self.path("note.txt")},
                {"file": good, "text": "я" * 200},
                {"file": good},
                size="1081x1920",
                music={"file": self.path("m.mp3")},
            )
        said = str(failed.exception)
        for number, reason in enumerate(
            ("нет файла", "длится 0:01.0", "время вида", "короче", "«txt»", "не видео", "до 120 знаков"), 1
        ):
            self.assertRegex(said, f"кусок {number}: .*{re.escape(reason)}")
        self.assertNotIn("кусок 8", said)
        self.assertRegex(said, "чётные ширина и высота")
        self.assertRegex(said, "музыка: нет файла")
        self.assertFalse(os.path.exists(self.path("ready.mp4")))


if __name__ == "__main__":
    unittest.main()
