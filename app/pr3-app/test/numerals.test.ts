import assert from 'node:assert/strict';
import { test } from 'node:test';
import { directionOf, shownNumerals, showWords } from '../src/numerals.ts';

test('Arabic text has Arabic numerals', () => {
  assert.equal(shownNumerals('عاصمة الإمارات هي أبوظبي، وتوجد فيها 7 إمارات.'), 'عاصمة الإمارات هي أبوظبي، وتوجد فيها ٧ إمارات.');
  assert.equal(shownNumerals('25% من 360 يساوي 90.'), '٢٥٪ من ٣٦٠ يساوي ٩٠.');
  assert.equal(shownNumerals('المجموع 1,371.20 درهم، أي 3.14 مرة.'), 'المجموع ١٬٣٧١٫٢٠ درهم، أي ٣٫١٤ مرة.');
  assert.equal(shownNumerals('الموعد 2026-12-30 الساعة 16:22.'), 'الموعد ٢٠٢٦-١٢-٣٠ الساعة ١٦:٢٢.');
  assert.equal(shownNumerals('من 1, 2, 3 إلى (15).'), 'من ١, ٢, ٣ إلى (١٥).');
  // Already written so.
  assert.equal(shownNumerals('فيها ٧ إمارات.'), 'فيها ٧ إمارات.');
});

test('names and addresses in Arabic text keep their digits', () => {
  for (const name of ['PR3', 'Galaxy S25', 'Windows 11', 'Qwen3.5-4B', 'https://example.com/2026/7', 'a7@example.com']) {
    assert.equal(shownNumerals(`استخدم ${name} في العمل اليومي مع الفريق كله`), `استخدم ${name} في العمل اليومي مع الفريق كله`);
  }
  assert.equal(shownNumerals('هل تعمل على Windows 11؟ نعم، 24 ساعة'), 'هل تعمل على Windows 11؟ نعم، ٢٤ ساعة');
  assert.equal(shownNumerals('عدد الإمارات 7 [1].'), 'عدد الإمارات ٧ [1].');
  assert.equal(shownNumerals('الإصدار 1.2.3 متاح'), 'الإصدار ١.٢.٣ متاح');
  // The sentence went on: this number is no part of the name.
  assert.equal(shownNumerals('اسم المدينة هو Dubai، 3 ملايين نسمة تقريبا'), 'اسم المدينة هو Dubai، ٣ ملايين نسمة تقريبا');
});

test('other languages keep theirs, and Persian has its own', () => {
  assert.equal(shownNumerals('Abu Dhabi, and it has 7 emirates.'), 'Abu Dhabi, and it has 7 emirates.');
  assert.equal(shownNumerals('The word إمارة appears 7 times here.'), 'The word إمارة appears 7 times here.');
  assert.equal(shownNumerals('7'), '7');
  assert.equal(shownNumerals('پایتخت امارات ابوظبی است و 7 امارت دارد.'), 'پایتخت امارات ابوظبی است و ۷ امارت دارد.');
});

test('a long line is quick', () => {
  const started = performance.now();
  shownNumerals('أ' + '1'.repeat(64_000) + '.'.repeat(64_000) + ' 1,2.3'.repeat(16_000));
  assert.ok(performance.now() - started < 1500);
});

test('a message runs in the direction of its words', () => {
  assert.equal(directionOf('PR3 يعمل على هاتفك.', true), 'rtl');
  assert.equal(directionOf('It works.', true), 'auto');
  assert.equal(directionOf('It works.', false), 'auto');
  const shown = (text: string) => {
    const node = { dir: '', textContent: '' };
    showWords(node as HTMLElement, text);
    return [node.dir, node.textContent];
  };
  assert.deepEqual(shown('PR3 يعرف 7 إمارات.'), ['rtl', 'PR3 يعرف ٧ إمارات.']);
  assert.deepEqual(shown('What does دبي mean? 7'), ['auto', 'What does دبي mean? 7']);
});
