import assert from 'node:assert/strict';
import { test } from 'node:test';

// The few DOM calls markdown.ts makes, recorded as a tree that prints compactly.
type Made = { tag: string; className: string; dir?: string; textContent: string; start?: number; children: (Made | { text: string })[] };
class Element implements Made {
  tag: string;
  className = '';
  textContent = '';
  start?: number;
  dir?: string;
  style: { listStyleType?: string } = {};
  children: (Made | { text: string })[] = [];
  constructor(tag: string) { this.tag = tag; }
  append(...nodes: (Made | { text: string })[]): void { this.children.push(...nodes); }
  appendChild<T extends Made | { text: string }>(node: T): T { this.children.push(node); return node; }
  get lastElementChild(): Made | { text: string } | null { return this.children[this.children.length - 1] ?? null; }
}
class OrderedList extends Element {}
Object.assign(globalThis, {
  HTMLOListElement: OrderedList,
  document: {
    createElement: (tag: string) => (tag === 'ol' ? new OrderedList(tag) : new Element(tag)),
    createTextNode: (text: string) => ({ text }),
    createDocumentFragment: () => new Element('#'),
  },
});
const { markdown, plain, withoutResultLines } = await import('../src/markdown.ts');

function printed(node: Made | { text: string }): string {
  if ('text' in node) return node.text;
  const inner = node.textContent + node.children.map(printed).join('');
  return node.tag === '#' ? inner : `<${node.tag}${node.className ? '.' + node.className : ''}>${inner}</${node.tag}>`;
}
const shown = (text: string) => printed(markdown(text) as unknown as Made);

test('the subset renders and everything else stays text', () => {
  assert.equal(shown('**Citation:** page 2'), '<p><strong>Citation:</strong> page 2</p>');
  assert.equal(shown('**bold**, *it*, ~~gone~~ and `code`'), '<p><strong>bold</strong>, <em>it</em>, <s>gone</s> and <code>code</code></p>');
  assert.equal(shown('# Title ##'), '<p.heading>Title</p>');
  assert.equal(shown('- one\n- two'), '<ul><li>one</li><li>two</li></ul>');
  assert.equal(shown('snake_case and 2*3*4'), '<p>snake_case and 2*3*4</p>');
  // A link is its words and where it goes, as text; an image is its words.
  assert.equal(shown('[site](https://example.com) ![logo](a.png)'), '<p>site (https://example.com) logo</p>');
  assert.equal(shown('<script>alert(1)</script>'), '<p><script>alert(1)</script></p>');
  assert.equal(shown('*unclosed [link'), '<p>*unclosed [link</p>');
  assert.equal(shown('**a __b__ *c* d**'), '<p><strong>a <strong>b</strong> <em>c</em> d</strong></p>');
});

test('Arabic text is drawn with Arabic numerals, outside code', () => {
  assert.equal(shown('فيها **7** إمارات و`x = 7`.'), '<p>فيها <strong>٧</strong> إمارات و<code>x = 7</code>.</p>');
  const list = (markdown('1. أبوظبي\n2. دبي 2') as unknown as Element).children[0] as Element;
  assert.equal(list.style.listStyleType, 'arabic-indic');
  assert.equal(printed(list), '<ol><li>أبوظبي</li><li>دبي ٢</li></ol>');
  assert.equal(plain('فيها **7** إمارات'), 'فيها 7 إمارات');
});

test('every block runs in the direction of its words', () => {
  const directions = (text: string) => (markdown(text) as unknown as Element).children.map((block) => (block as Element).dir);
  assert.deepEqual(directions('## Heading\n\nWords.\n\n- one\n\n> said'), ['auto', 'auto', 'auto', 'auto']);
  // Also when the first letters are a name's.
  assert.deepEqual(
    directions('## PR3 والمدن\n\nPR3 يعمل على هاتفك.\n\n1. Abu Dhabi\n2. دبي\n\n> قال ذلك.'),
    ['rtl', 'rtl', 'rtl', 'rtl'],
  );
  // English words quoted in an Arabic answer keep their own direction, and code has none.
  assert.deepEqual(directions('هذه هي الجملة التي طلبتها مني اليوم:\n\nIt works.\n\n```\nx = 7\n```'), ['rtl', 'auto', undefined]);
});

test('plain() leaves the words to speak', () => {
  assert.equal(plain('# Title\n- **one** and [site](https://example.com)\n*it* `x`'), 'Title\none and site\nit x');
});

// Spoken, a reply's own "Recorded result" line would sound like PR3's, read right after it.
test('withoutResultLines() drops a reply\'s imitation of the recorded result', () => {
  const reply = plain('Paid.\n\n---\n**Recorded result:** Payment sent\n> RECORDED RESULT - done\nThe recorded result is below.');
  assert.equal(withoutResultLines(reply), 'Paid.\n\n---\nThe recorded result is below.');
  assert.equal(withoutResultLines('Nothing recorded, result pending.'), 'Nothing recorded, result pending.');
  const started = performance.now();
  withoutResultLines(' -'.repeat(64_000) + 'x');
  assert.ok(performance.now() - started < 1500);
});

// Model output is untrusted and is drawn again as it streams: marks and brackets with no
// partner once made one long line take seconds to draw (quadratic in its length).
test('long lines of unpartnered marks draw in linear time', () => {
  const lines = {
    stars: '*a '.repeat(21_000),
    brackets: '['.repeat(64_000),
    links: '[a]('.repeat(16_000),
    heading: '# a' + ' #'.repeat(32_000) + 'b',
    blank: '\n'.repeat(64_000),
    // Read again at each level, nested marks once also ran out of stack.
    nested: '__'.repeat(8_000) + 'x' + '__'.repeat(8_000),
    separator: '- ' + ' '.repeat(64_000) + 'a\u2028b',
  };
  for (const [name, text] of Object.entries(lines)) {
    const started = performance.now();
    markdown(text);
    plain(text);
    const took = performance.now() - started;
    assert.ok(took < 1500, `${name}: ${took.toFixed(0)} ms`);
  }
});
