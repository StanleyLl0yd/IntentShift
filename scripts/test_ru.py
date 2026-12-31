"""Regression checks against the shipped UTF-8 word list."""

import unittest
from pathlib import Path

DICTIONARY = Path(__file__).resolve().parents[1] / "dictionaries/ru_common.txt"
WORDS = set(DICTIONARY.read_text(encoding="utf-8").split())


class RussianForms(unittest.TestCase):
    def test_adjectives(self):
        for lemma in sorted(WORDS):
            if lemma.endswith(("кий", "гий", "хий", "жий", "ший", "чий", "щий")):
                stem = lemma[:-2]
                with self.subTest(lemma=lemma):
                    singular = "ого ое ой ом ому" if stem[-1] in "кгх" else "его ее ей ем ему"
                    endings = f"ая ую ие им ими их {singular}".split()
                    self.assertFalse({stem + suffix for suffix in endings} - WORDS)
        invalid = {
            w for w in WORDS
            if len(w) >= 3 and w[-3] in "кгхжшчщ" and w[-2:] in {"яя", "юю", "ый", "ые"}
        }
        self.assertFalse(invalid)
        self.assertFalse({
            "высокую", "горячую", "хорошую", "внешнюю", "третью",
            "большие", "городской", "синяя", "большого", "новую",
        } - WORDS)

    def test_nouns_and_verbs(self):
        self.assertFalse({
            "денег", "ошибок", "активаций", "ключи", "окна", "ночам",
            "бегут", "пишу", "создаю", "отправлю", "выполни", "ответь",
        } - WORDS)
        self.assertFalse(WORDS & {
            "деньгиы", "ошибкы", "активациь", "ключы", "окн", "ночям",
            "бежаем", "браем", "создаваем", "отправю", "выполнь", "ответи",
        })


if __name__ == "__main__":
    unittest.main()
