# Ostrin

> Ostrin is a statically typed language for scientific and general programs. The compiler, `ostrinc`, checks physical
> units, runs programs directly and compiles them to native executables. This page is written for language models and
> coding agents: Ostrin is young, so do not guess its syntax from other languages. Every program below is run by the
> compiler's test suite.

## Work loop

```text
ostrinc --check --json file.ostrin    one JSON object per error: code, message, line, column
ostrinc --run file.ostrin             check and run
ostrinc --test file.ostrin            run every test_* function
ostrinc --fmt --write file.ostrin     format in place
ostrinc --compile file.ostrin --out program.exe    native program; repeating it unchanged takes about 0.1 s
ostrinc --guide                       print this page
ostrinc --mcp                         MCP server with tools to check, run, test and format
```

When an error has a `fix`, replace the text from `line`:`column` up to `end_line`:`end_column` (starting at 1, end not
included) with `replacement`, then check again. Apply the last fix of a line first. All errors are reported at once.

## Differences that matter

- No `let`, `var` or `const`: write `x = 1`. Write `mut x = 1` to be able to change it. `x += 1` works; `x++` does not exist.
- No semicolons. Record fields go one per line, without commas.
- The last expression of a block is its value; `return` is only needed to leave early.
- A branch that leaves needs no value: `n = match read { Ok(n) => n, Err(e) => return 0 }`, and the same with `break`,
  `continue` and `panic("why")`. An arm can also be a statement: `Add(n) => total += n,`.
- A function that can only fail returns `Result<Void, String>`; it ends with `Ok(())`.
- `if` and `match` are expressions, and their branches give one type. Conditions must be `Bool`; use `and`, `or`, `not`.
- `to`, `step`, `until`, `in` and the other words of the language are not names, not even of a field.
- A `self` that the method changes is `mut self`, in the trait and in the `impl`.
- There is no `null` and there are no exceptions: use `Option<T>` and `Result<T, E>`. `try` passes an error on.
- `0 until n` leaves out `n`; `0 to n` includes it; `0 to n step 2` skips. Outside a `for` a range is a `List<Int>`:
  `(1 to n).map(fn(x) { x * x }).sum()`.
- `Int` and `Float` do not mix on their own: write `n as Float`. `as` converts everything to its left, so use
  parentheses after another operand: `1.0 + (n as Float)`. Integer overflow stops the program.
- Text joins with text only: use `"${value}"` or `value.to_string()`.
  `impl Point { fn to_string(self) -> String { ... } }` gives a type its own text, which `print` and collections use too.
- Operands and arguments are evaluated from left to right. `and`, `or`, `unwrap_or` and `ok_or` evaluate their right side
  only when they need it.
- A `for` loop visits the elements that the list had when the loop started, even if its body changes the list. It goes
  through lists, sets, ranges of `Int` and channels; use `text.chars()` for a text and `keys()` for a map.
- `loop { ... }` repeats until `break`; `x = loop { ... break value }` gives the loop a value.
- Every value of a list, set or map literal has the same type: `[1, 2.5]` is an error.
- `==` on a record or an enum needs `Eq` after its name (`record Point: Eq {`), and `<` needs `Ord`.
- Where a `List<dyn Trait>` is expected, write the list there: `[circle, square]`. A `List<Circle>` is another type.
- A record field can hold a function, and it is called like a method: `record Tool { run: fn(String) -> String }`, then
  `tool.run("x")`. `mut items = []` takes its type from its first use; write `mut items: List<Int> = []` when nothing tells it.
- Lambdas are `fn(x) { x + 1 }`. Their parameters take the types of the calls; a native program needs one type for each, so
  write a generic function when you call it with several. Constructors such as `Circle(1.0)` and `Some(1)` are written without the type name.

## Values, functions and control flow

```ostrin
fn classify(n: Int) -> String {
    if n < 0 {
        "negative"
    } else if n == 0 {
        "zero"
    } else {
        "positive"
    }
}

fn main() -> Void {
    limit = 3
    mut total = 0
    for i in 0 until limit {
        total = total + i
    }
    while total < 10 {
        total = total + 1
    }
    print("total ${total}, ${classify(-4)}")
    print(7 / 2)
    print(7 as Float / 2.0)
}
```

Output:

```text
total 10, negative
3
3.5
```

## Records, enums and match

```ostrin
record Point {
    x: Float
    y: Float
    mut label: String = "point"
}

enum Shape {
    Circle(radius: Float)
    Rect(width: Float, height: Float)
    Empty
}

impl Point {
    fn shifted(self, dx: Float) -> Point {
        Point { x: self.x + dx, y: self.y }
    }
}

fn area(shape: Shape) -> Float {
    match shape {
        Circle(radius: r) => 3.0 * r * r,
        Rect(width: w, height: h) => w * h,
        Empty => 0.0,
    }
}

fn main() -> Void {
    p = Point { x: 1.0, y: 2.0 }
    mut q = p.shifted(0.5)
    q.label = "moved"
    print("${q.label} ${q.x}")
    print(area(Rect(width: 2.0, height: 3.5)))
    print(area(Circle(1.0)) + area(Empty))
}
```

Output:

```text
moved 1.5
7
3
```

`match` must cover every case. Use `_ => ...` for the rest. In `Rect(w, h)` the names that are not fields take the fields
in order. Literals and ranges work anywhere in a pattern:
`Some(3)`, `-5 to -1`, `'a' to 'f'`.

## Lists, maps and sets

```ostrin
fn main() -> Void {
    mut words = ["pear", "fig"]
    words.push("apple")
    print(words.length())
    print(words[0])
    print(words.map(fn(w) { w.length() }))
    print(words.filter(fn(w) { w.length() > 3 }).join(", "))
    print([1, 2, 3].fold(0, fn(a, b) { a + b }))
    print(words.sorted())
    print(words.sorted_by(fn(w) { w.length() }).first())
    print(words.contains("fig"))
    print([3, 1, 2].sum() + [3, 1, 2].max().unwrap())
    print(words.pop().unwrap_or("none"))

    mut stock = Map<String, Int>()
    stock.set("nails", 40)
    print(stock.get("nails").unwrap_or(0) + stock.get("screws").unwrap_or(0))
    print(stock.contains_key("screws"))
    stock["nails"] = 38
    print(stock["nails"])

    mut seen = Set<Int>()
    seen.add(4)
    seen.add(4)
    print(seen.count())
}
```

Output:

```text
3
pear
[4, 3, 5]
pear, apple
6
[apple, fig, pear]
Some(fig)
true
9
apple
40
false
38
1
```

Lists, methods that change the list (it must be `mut`): `push`, `set(index, value)`, `insert(index, value)`,
`remove_at(index)`, `pop` (an `Option`), `clear`. Methods that leave it as it was: `length`, `is_empty`, `get(index)`,
`first`, `last`, `max`, `min` (each an `Option`), `contains(value)`, `index_of(value)` (an `Option<Int>`),
`slice(start, end)`, `concat(other)`, `reversed`, `sorted`, `sorted_by(fn(x) { key })`, `sum`, `map`, `filter`, `fold`,
`find`, `any`, `all`, `join`. There is no `sort` in place: write `xs = xs.sorted()`. `contains` needs elements with
`Eq`, and `sorted`, `max` and `min` need `Ord`; `enum Level: Eq, Ord {` orders the variants as they are declared.
Also `take(n)`, `skip(n)`, `chunks(size)`, `flatten`, `flat_map(f)`, `position(test)` (an `Option<Int>`), `reduce(f)`,
`max_by(key)`, `min_by(key)` (each an `Option`), `unique`, `to_set`, `group_by(key)` (a `Map<K, List<T>>`),
`count_if(test)`, `take_while(test)`, `skip_while(test)`, `windows(size)`, `map_indexed(fn(i, x) { ... })`,
`zip_with(other, fn(a, b) { ... })` and, with `mut`, `extend(other)`. There are no tuples: `map_indexed` and `zip_with` take
the place of `enumerate` and `zip`.

Maps: `m[key]` (stops the program if the key is missing), `m[key] = value`, `set`, `get` (an `Option`),
`get_or(key, default)`, `remove`, `contains_key`, `keys`, `values`, `length` (or `count`), `is_empty`, `merge(other)` (a new
map where `other` wins), `filter(fn(k, v) { ... })`, `map_values(f)`, `clear`. `m.update(key, default, f)` changes the
value under a key; to count: `m.update(w, 0, fn(n) { n + 1 })`.
Sets: `add`, `contains`, `remove`, `length` (or `count`), `is_empty`, `to_list`, `union`, `intersection`, `difference`,
`is_subset`, `clear`.

Strings: `length`, `is_empty`, `slice(start, end)`, `char_at`, `trim`, `trim_start`, `trim_end`, `split`, `lines`, `words`,
`chars`, `contains`, `starts_with`, `ends_with`, `strip_prefix`, `strip_suffix`, `index_of`, `last_index_of`, `before(part)`,
`after(part)` (the last six return an `Option`), `count(part)`, `replace`, `repeat(n)`, `reversed`,
`pad_left(width, fill)`, `pad_right(width, fill)`, `to_upper`, `to_lower`, `to_int`, `to_float` (the last two return a `Result`). Chars: `is_digit`, `is_ascii_letter`,
`is_whitespace`, `codepoint`. Numbers: `abs`, `min(other)`, `max(other)`, `clamp(low, high)`; `n.pow(k)` and `n.to_float()`
of an `Int`; `x.round()`, `x.floor()`, `x.ceil()`, `x.sqrt()`, `x.is_nan()` and `x.to_fixed(2)` (a text with two decimals)
of a `Float`.

Options: `is_some`, `is_none`, `unwrap`, `unwrap_or(value)`, `unwrap_or_else(f)`, `expect(message)`, `map`, `and_then`,
`or_else(f)`, `filter`, `ok_or(error)`. Results: `is_ok`, `is_err`, `unwrap`, `unwrap_or`, `unwrap_or_else(f)`,
`expect(message)`, `map`, `map_err`, `and_then`, `ok`, `err` (the last two return an `Option`).

A program can add methods to these types: `impl Show for Int { ... }`, `impl<T: Show> Show for List<T> { ... }` or
`impl String { fn shout(self) -> String { self.to_upper() + "!" } }`. The name must be new for that type. A number or
a text cannot be a `dyn Trait`: put it in a record.

## JSON

```ostrin
import std.json

fn main() -> Void {
    text = "{\"tool\": \"add\", \"args\": [1, 2.5], \"ok\": true}"
    match json.parse(text) {
        Ok(call) => {
            name = call.get("tool").and_then(fn(v) { v.as_text() }).unwrap_or("?")
            args = call.get("args").and_then(fn(v) { v.as_list() }).unwrap_or([])
            total = args.map(fn(v) { v.as_number().unwrap_or(0.0) }).sum()
            reply = json.object(["tool": json.text_value(name), "total": json.number_value(total)])
            print(reply)
        },
        Err(reason) => print(reason),
    }
    print(json.parse("[1, 2"))
}
```

Output:

```text
{"tool":"add","total":3.5}
Err(expected ',' or ']' in JSON array (line 1, column 6))
```

A `json.Value` has `get(key)`, `at(index)`, `as_text`, `as_number`, `as_int`, `as_bool` and `as_list`, which return an
`Option`, and `is_null`. `print` and `${}` give its JSON text; `json.pretty(value)` gives one with lines. Build values with
`json.object(map)`, `array_value(list)`, `text_value`, `number_value`, `int_value`, `bool_value` and `null_value()`.

## Tasks and channels

```ostrin
record Ask {
    question: String
    reply: Channel<String>
}

fn main() -> Void {
    asks = channel<Ask>()
    server = spawn {
        for ask in asks { ask.reply.send("answer to ${ask.question}") }
        "server ended"
    }
    reply = channel<String>()
    asks.send(Ask { question: "q1", reply: reply })
    match reply.receive() {
        Some(text) => print(text),
        None => print("closed"),
    }
    asks.close()
    print(server.join())
}
```

Output:

```text
answer to q1
server ended
```

- `spawn { ... }` gives a `Task<T>`: `join()` returns the value of its block and `cancel()` returns a `Bool`.
  `spawn_scope { ... }` ends when every task started in it has ended.
- A task that waits (`receive`, `select([a, b])`, `join`, `yield()`) lets the others go on, in the same order in every run.
- `receive()` gives `None` only when the channel is closed and empty. If nobody can ever answer, the program stops with
  an error that says what it waited for. Close a channel that a `for` goes over.

## Errors

```ostrin
fn half(text: String) -> Result<Int, String> {
    n = try text.to_int()
    if n % 2 == 0 {
        Ok(n / 2)
    } else {
        Err("${n} is odd")
    }
}

fn main() -> Void {
    for text in ["8", "7"] {
        match half(text) {
            Ok(value) => print(value),
            Err(message) => print(message),
        }
    }
}
```

Output:

```text
4
7 is odd
```

`text.to_int()` and `text.to_float()` give a `Result`; `first`, `get` and `pop` give an `Option`. Files need no import:
`read_file(path)` gives `Result<String, String>`, `write_file(path, text)` gives a `Result` too, and `file_exists(path)` a `Bool`.

## Units

A number followed by a unit is a quantity. Adding a length to a time is a compile error. `v as km/h` converts.

```ostrin
fn speed(distance: Quantity<Length>, time: Quantity<Time>) -> Quantity<Length / Time> {
    distance / time
}

fn main() -> Void {
    v = speed(100 m, 20 s)
    print(v)
    print(1 km + 500 m)
}
```

Output:

```text
5 m/s
1.5 km
```

## Tests

A test is a function whose name starts with `test_`. It fails when an `assert` does.

```ostrin
fn double(n: Int) -> Int {
    n * 2
}

fn test_double() -> Void {
    assert(double(4) == 8)
}

fn main() -> Void {
    print(double(21))
}
```

Output:

```text
42
```

## Modules

`import geometry` loads `geometry.ostrin` next to the entry file: call `geometry.area(...)`. Import types by name:
`import geometry.{Shape}`. Only items marked `pub` can be imported. The standard library is under `std`, for example
`import std.data`.

## More

- [Language reference](https://github.com/sircalch/Ostrin/blob/main/docs/design/17-referencia-del-lenguaje.md) (Spanish)
- [Examples](https://github.com/sircalch/Ostrin/tree/main/examples), all run by the test suite
- [Source](https://github.com/sircalch/Ostrin)
