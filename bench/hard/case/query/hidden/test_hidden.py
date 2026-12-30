import copy
import unittest

from query import QueryError, query

ROWS = [
    {"n": 1, "t": "a", "b": True, "x": None},
    {"n": 2, "t": "b", "b": False},
    {"n": None, "t": "a", "b": True, "x": 5},
    {"n": 4, "t": None, "b": None, "x": 5},
    {"n": 2.5, "t": "it's", "b": False, "x": 7},
]


def numbers(condition, rows=ROWS):
    """The places of the rows a condition keeps."""
    rows = [{**row, "place": place} for place, row in enumerate(rows)]
    return [row["place"] for row in query(f"SELECT place WHERE {condition}", rows)]


class Hidden(unittest.TestCase):
    def wrong(self, *texts, rows=ROWS):
        for text in texts:
            with self.assertRaises(QueryError, msg=text):
                query(text, rows)

    def test_reading(self):
        self.assertEqual(query("  select\n n\t,t limit 1 ", ROWS), [{"n": 1, "t": "a"}])
        self.assertEqual(query("SELECT n AS t,t AS n LIMIT 1", ROWS), [{"t": 1, "n": "a"}])
        self.assertEqual(query("SELECT _a1,N", [{"_a1": 1, "N": 2, "n": 3}]), [{"_a1": 1, "N": 2}])
        self.assertEqual(list(query("SELECT t,n LIMIT 1", ROWS)[0]), ["t", "n"])
        self.assertEqual(numbers("n=1 OR n=2"), [0, 1])
        self.assertEqual(numbers("t='it''s'"), [4])
        self.assertEqual(numbers("t = 'x AND y' OR t = 'a'"), [0, 2])
        self.assertEqual(numbers("n > -1.5 and n < 2.5"), [0, 1])
        self.assertEqual(numbers("1 = 1"), [0, 1, 2, 3, 4])
        self.assertEqual(numbers("2 < n"), [3, 4])
        self.assertEqual(query("SELECT missing LIMIT 1", ROWS), [{"missing": None}])

    def test_wrong_queries(self):
        self.wrong(
            "SELECT n,", "SELECT ,n", "SELECT n t", "SELECT n AS", "SELECT n, n", "SELECT n, t AS n",
            "SELECT *, n", "SELECT * AS a", "SELECT 1", "SELECT n AS 'x'", "SELECT 1a", "SELECT where",
            "SELECT n WHERE", "SELECT n WHERE n", "SELECT n WHERE n =", "SELECT n WHERE n = 1 2",
            "SELECT n WHERE n == 1", "SELECT n WHERE n <> 1", "SELECT n WHERE (n = 1",
            "SELECT n WHERE n = 1)", "SELECT n WHERE n = 'a", "SELECT n WHERE n IS 1",
            "SELECT n WHERE n IN ()", "SELECT n WHERE n IN (t)", "SELECT n WHERE n IN 1",
            "SELECT n WHERE n = 1 AND", "SELECT n WHERE NOT", "SELECT n WHERE COUNT(*) = 1",
            "SELECT n WHERE n = limit", "SELECT n WHERE n = 1.", "SELECT n WHERE n = .5",
            "SELECT n GROUP n", "SELECT n GROUP BY", "SELECT n GROUP BY 1", "SELECT n ORDER BY",
            "SELECT n ORDER BY n UP", "SELECT n LIMIT", "SELECT n LIMIT -1", "SELECT n LIMIT 1.0",
            "SELECT n LIMIT 1 ORDER BY n", "SELECT n ORDER BY n WHERE n = 1", "SELECT n;",
            "SELECT SUM(*)", "SELECT SUM()", "SELECT SUM n", "SELECT TOTAL(n)", "SELECT SUM(1)",
            "UPDATE n", "SELECT n FROM t", "SELECT SUM(n) AS a, COUNT(*) AS a",
        )

    def test_unknown(self):
        self.assertEqual(numbers("x = 5"), [2, 3])
        self.assertEqual(numbers("x != 5"), [4])
        self.assertEqual(numbers("NOT x = 5"), [4])
        self.assertEqual(numbers("x = NULL"), [])
        self.assertEqual(numbers("NOT x = NULL"), [])
        self.assertEqual(numbers("NULL = NULL OR n = 1"), [0])
        self.assertEqual(numbers("x IS NULL"), [0, 1])
        self.assertEqual(numbers("x IS NOT NULL AND NOT t IS NULL"), [2, 4])
        self.assertEqual(numbers("NOT (x = 5 AND n = 4)"), [0, 1, 4])
        self.assertEqual(numbers("NOT (x = 5 OR n = 1)"), [4])
        self.assertEqual(numbers("x < 6 OR n > 0"), [0, 1, 2, 3, 4])
        self.assertEqual(numbers("missing > 1"), [])

    def test_lists_of_values(self):
        self.assertEqual(numbers("n IN (1, 4)"), [0, 3])
        self.assertEqual(numbers("n NOT IN (1, 4)"), [1, 4])
        self.assertEqual(numbers("NOT n IN (1, 4)"), [1, 4])
        self.assertEqual(numbers("n IN (1, NULL)"), [0])
        self.assertEqual(numbers("n NOT IN (1, NULL)"), [])
        self.assertEqual(numbers("1 IN (1, 2)"), [0, 1, 2, 3, 4])
        self.assertEqual(numbers("t IN (1, 'a')"), [0, 2])

    def test_binding(self):
        self.assertEqual(numbers("n = 1 OR n = 2 AND t = 'a'"), [0])
        self.assertEqual(numbers("(n = 1 OR n = 2) AND t = 'b'"), [1])
        self.assertEqual(numbers("NOT n = 1 AND t = 'a'"), [])
        self.assertEqual(numbers("NOT NOT n = 1"), [0])
        self.assertEqual(numbers("NOT (NOT (n = 1))"), [0])

    def test_kinds(self):
        self.assertEqual(numbers("b = TRUE"), [0, 2])
        self.assertEqual(numbers("b = 1"), [])
        self.assertEqual(numbers("b != 1"), [0, 1, 2, 4])
        self.assertEqual(numbers("n = TRUE"), [])
        self.assertEqual(numbers("n IN (TRUE, 2)"), [1])
        self.assertEqual(numbers("n = '1'"), [])
        self.assertEqual(numbers("n = 1.0"), [0])
        self.assertEqual(numbers("FALSE < TRUE AND n = 1"), [0])
        self.wrong("SELECT n WHERE n < 'a'", "SELECT n WHERE b > 0", "SELECT n WHERE t >= n")
        self.assertEqual(query("SELECT n WHERE x < 'a'", ROWS[:2]), [])

    def test_groups(self):
        self.assertEqual(
            query("SELECT t, COUNT(*), count( n ), SUM(n) AS s GROUP BY t", ROWS),
            [
                {"t": "a", "COUNT(*)": 2, "COUNT(n)": 1, "s": 1},
                {"t": "b", "COUNT(*)": 1, "COUNT(n)": 1, "s": 2},
                {"t": None, "COUNT(*)": 1, "COUNT(n)": 1, "s": 4},
                {"t": "it's", "COUNT(*)": 1, "COUNT(n)": 1, "s": 2.5},
            ],
        )
        self.assertEqual(query("SELECT x GROUP BY x", ROWS), [{"x": None}, {"x": 5}, {"x": 7}])
        self.assertEqual(len(query("SELECT COUNT(*) GROUP BY b, x", ROWS)), 5)
        mixed = [{"k": 1}, {"k": True}, {"k": 1.0}, {"k": "1"}]
        self.assertEqual(
            [row["c"] for row in query("SELECT k, COUNT(*) AS c GROUP BY k", mixed)], [2, 1, 1]
        )
        self.assertEqual(
            query("SELECT t AS name, MAX(n) WHERE n > 1 GROUP BY t ORDER BY name LIMIT 2", ROWS),
            [{"name": None, "MAX(n)": 4}, {"name": "b", "MAX(n)": 2}],
        )

    def test_totals(self):
        self.assertEqual(
            query("SELECT COUNT(*), COUNT(n), SUM(n), MIN(n), MAX(t), AVG(n)", ROWS),
            [{"COUNT(*)": 5, "COUNT(n)": 4, "SUM(n)": 9.5, "MIN(n)": 1, "MAX(t)": "it's",
              "AVG(n)": 2.375}],
        )
        nothing = [{"COUNT(*)": 0, "COUNT(n)": 0, "SUM(n)": None, "MIN(n)": None, "AVG(n)": None}]
        self.assertEqual(query("SELECT COUNT(*), COUNT(n), SUM(n), MIN(n), AVG(n)", []), nothing)
        self.assertEqual(query("SELECT COUNT(*) GROUP BY n", []), [])
        self.assertEqual(query("SELECT COUNT(*) LIMIT 0", ROWS), [])
        average = query("SELECT AVG(n)", [{"n": 2}, {"n": 4}])[0]["AVG(n)"]
        self.assertEqual((average, type(average)), (3.0, float))
        self.wrong("SELECT SUM(t)", "SELECT AVG(b)", "SELECT SUM(b)", "SELECT n, COUNT(*)",
                   "SELECT * GROUP BY n", "SELECT t GROUP BY n", "SELECT n AS t GROUP BY t")
        self.wrong("SELECT n, COUNT(*)", "SELECT * GROUP BY n", rows=[])
        self.wrong("SELECT MIN(k)", "SELECT MAX(k)", rows=[{"k": 1}, {"k": "a"}])
        self.wrong("SELECT MAX(k)", rows=[{"k": 1}, {"k": True}])

    def test_order(self):
        def names(text, rows=ROWS):
            return [row["n"] for row in query(text, rows)]

        self.assertEqual(names("SELECT n ORDER BY n"), [None, 1, 2, 2.5, 4])
        self.assertEqual(names("SELECT n ORDER BY n DESC"), [4, 2.5, 2, 1, None])
        self.assertEqual(names("SELECT n, b ORDER BY b ASC, n DESC"), [4, 2.5, 2, 1, None])
        self.assertEqual(names("SELECT n, b ORDER BY b DESC"), [1, None, 2, 2.5, 4])
        self.assertEqual(names("SELECT n, x ORDER BY x DESC, n"), [2.5, None, 4, 1, 2])
        self.assertEqual(names("SELECT * ORDER BY t, n DESC"), [4, 1, None, 2, 2.5])
        self.wrong("SELECT n ORDER BY t", "SELECT n AS m ORDER BY n")
        self.wrong("SELECT k ORDER BY k", rows=[{"k": 1}, {"k": "a"}])
        self.wrong("SELECT k ORDER BY k", rows=[{"k": 1}, {"k": False}])

    def test_rows_stay_as_they_are(self):
        before = copy.deepcopy(ROWS)
        got = query("SELECT * ORDER BY n DESC", ROWS)
        self.assertEqual(got[-1], ROWS[2])
        got[0]["n"] = 99
        got.clear()
        self.assertEqual(ROWS, before)
        self.assertEqual(query("SELECT * WHERE n = 2", ROWS), [{"n": 2, "t": "b", "b": False}])
