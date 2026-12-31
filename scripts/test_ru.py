"""Regression checks against the shipped UTF-8 word list."""

import unittest
from pathlib import Path

WORDS = set((Path(__file__).resolve().parents[1] / "dictionaries/ru_common.txt")
            .read_text(encoding="utf-8").split())


class RussianForms(unittest.TestCase):
    def test_adjectives(self):
        for lemma in sorted(WORDS):
            if lemma.endswith(("кий", "гий", "хий", "жий", "ший", "чий", "щий")):
                stem = lemma[:-2]
                with self.subTest(lemma=lemma):
                    self.assertTrue({stem + "ую", stem + "ая"} <= WORDS)
                    ending = "ого" if stem[-1] in "кгх" else "его"
                    self.assertTrue(stem + ending in WORDS)
        self.assertFalse({w for w in WORDS if w.endswith(("яя", "юю", "ый", "ые"))
                          and w[-3:-2] in set("кгхжшчщ")})
        self.assertTrue({"высокую", "горячую", "хорошую", "внешнюю", "третью",
                         "большие", "городской", "синяя"} <= WORDS)

    def test_nouns_and_verbs(self):
        self.assertTrue({"денег", "ошибок", "активаций", "ключи", "окна",
                         "бегут", "пишу", "создаю", "отправлю"} <= WORDS)
        self.assertFalse(WORDS & {"деньгиы", "ошибкы", "активациь", "ключы",
                                  "окн", "бежаем", "писаем", "создаваем", "отправю"})


if __name__ == "__main__":
    unittest.main()
