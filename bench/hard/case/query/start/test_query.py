import unittest

from query import QueryError, query

PEOPLE = [
    {"name": "Ada", "age": 36, "city": "London"},
    {"name": "Bo", "age": 17, "city": "Oslo"},
    {"name": "Cy", "age": 52, "city": None},
    {"name": "Di", "age": 36, "city": "Oslo"},
]


class Queries(unittest.TestCase):
    def test_columns_and_conditions(self):
        got = query("SELECT name WHERE age >= 18 AND NOT city = 'Oslo'", PEOPLE)
        self.assertEqual(got, [{"name": "Ada"}])

    def test_order(self):
        got = query("select name, age order by age desc, name limit 3", PEOPLE)
        self.assertEqual([row["name"] for row in got], ["Cy", "Ada", "Di"])

    def test_groups(self):
        got = query("SELECT city, COUNT(*) AS people, AVG(age) GROUP BY city", PEOPLE)
        self.assertEqual(got[1], {"city": "Oslo", "people": 2, "AVG(age)": 26.5})
        self.assertEqual(len(got), 3)

    def test_errors(self):
        for text in ("", "SELECT", "SELECT name WHERE", "SELECT name LIMIT 1 2"):
            with self.assertRaises(QueryError):
                query(text, PEOPLE)
