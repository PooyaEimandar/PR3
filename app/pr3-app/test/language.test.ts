import assert from 'node:assert/strict';
import { test } from 'node:test';
import { base, byLanguage, callLanguageChoices, callLanguageFor, hasLanguage, languageOf, nameOf, nextLanguage, parseLanguages, scriptOf } from '../src/language.ts';

test('saved languages keep their order and drop anything malformed or turned off', () => {
  const saved = JSON.stringify([
    { tag: 'en-US', on: true },
    { tag: 'fa', on: false },
    { tag: 'not a tag' },
    'ar',
    { tag: 'ar' },
    { tag: 'ar' },
  ]);
  assert.deepEqual(parseLanguages(saved), ['en-US', 'ar']);
  assert.deepEqual(parseLanguages('{"tag":"en"}'), []);
  assert.deepEqual(parseLanguages('not json'), []);
  assert.deepEqual(parseLanguages(null), []);
});

test('a language is on a device in any region the engines fall back to', () => {
  assert.equal(hasLanguage(['ar-001', 'en-US'], 'ar'), true);
  assert.equal(hasLanguage(['ar-001', 'en-US'], 'ar-SA'), true);
  assert.equal(hasLanguage(['en-US'], 'en-GB'), true);
  assert.equal(hasLanguage(['ar-001', 'en-US'], 'fa-IR'), false);
});

test('the language switch goes round the languages that are on', () => {
  assert.equal(nextLanguage(['en-US', 'fa-IR', 'ar'], 'en-US'), 'fa-IR');
  assert.equal(nextLanguage(['en-US', 'fa-IR', 'ar'], 'ar'), 'en-US');
  assert.equal(nextLanguage(['en-US', 'fa-IR'], 'de-DE'), 'en-US');
  assert.equal(nextLanguage(['en-US'], null), 'en-US');
  assert.equal(nextLanguage([], 'en-US'), null);
});

test('the script of a sentence is the one most of its letters are in', () => {
  assert.equal(scriptOf('سلام دوست عزیزم، OK?'), 'Arab');
  assert.equal(scriptOf('سلام means hello'), 'Latn');
  assert.equal(scriptOf('It is 5 pm.'), 'Latn');
  assert.equal(scriptOf('今日はいい天気'), 'Jpan');
  assert.equal(scriptOf('今天天气很好'), 'Hani');
  assert.equal(scriptOf('Привет'), 'Cyrl');
  assert.equal(scriptOf('42 + 7 = 49'), null);
});

test('each sentence is said by a voice for the language it is written in', () => {
  const speaking = ['en-US', 'fa-IR', 'ar'];
  // The listening language's own voice says what fits it.
  assert.equal(languageOf('It is sunny.', speaking, 'en-US'), null);
  assert.equal(languageOf('هوا آفتابی است.', speaking, 'en-US'), 'fa-IR');
  assert.equal(languageOf('الطقس جميل اليوم.', speaking, 'en-US'), 'ar');
  // Persian and Arabic are told apart by the letters only one of them writes.
  assert.equal(languageOf('الطقس مشمس اليوم في المدينة.', speaking, 'fa-IR'), 'ar');
  assert.equal(languageOf('هوا آفتابی است.', speaking, 'ar'), 'fa-IR');
  // Letters both write keep the listening language when it fits, else the first on.
  assert.equal(languageOf('سلام', speaking, 'ar'), null);
  assert.equal(languageOf('سلام', speaking, 'en-US'), 'fa-IR');
  // Urdu, whose script some systems name as a style of the Arabic one.
  assert.equal(languageOf('سلام میرے دوست.', ['en-US', 'ur-Aran-PK'], 'en-US'), 'ur-Aran-PK');
  // English while listening in Persian.
  assert.equal(languageOf('Here it is.', speaking, 'fa-IR'), 'en-US');
  // No voice on for its script: said with the listening language's voice.
  assert.equal(languageOf('هوا آفتابی است.', ['en-US'], 'en-US'), null);
  assert.equal(languageOf('42.', speaking, 'en-US'), null);
});

test('a reply in two languages is said in runs, one voice each', () => {
  const speaking = ['en-US', 'fa-IR'];
  assert.deepEqual(byLanguage(['Here it is in Persian.', 'سلام دوست من.', '42.', 'Bye.'], speaking, 'en-US'), [
    { text: 'Here it is in Persian.', language: null },
    { text: 'سلام دوست من.\n42.', language: 'fa-IR' },
    { text: 'Bye.', language: null },
  ]);
  // One language: the whole reply in one run, as before.
  assert.deepEqual(byLanguage(['One.', 'Two.'], ['en-US'], 'en-US'), [{ text: 'One.\nTwo.', language: null }]);
  assert.deepEqual(byLanguage([], speaking, 'en-US'), []);
});

test('a call speaks the first language it can of those the user uses, else English', () => {
  const calls = ['ar', 'de', 'en', 'en-GB', 'fr', 'pt'];
  assert.equal(callLanguageFor(calls, ['en-US']), 'en');
  assert.equal(callLanguageFor(calls, ['en-GB']), 'en-GB');
  assert.equal(callLanguageFor(calls, ['en_gb']), 'en-GB');
  assert.equal(callLanguageFor(calls, ['pt-BR']), 'pt');
  // Persian is not spoken in calls: the next language the user has is.
  assert.equal(callLanguageFor(calls, ['fa-IR', null, 'ar-SA']), 'ar');
  assert.equal(callLanguageFor(calls, ['fa', undefined]), 'en');
  assert.equal(callLanguageFor(calls, []), 'en');
});

test('the language button of a call offers the user\'s languages that are downloaded, and names those calls do not speak', () => {
  const calls = ['ar', 'de', 'en', 'en-GB', 'fr'];
  const mine = ['ur-PK', 'en-US', 'ar-SA', 'ar-EG', 'de-DE'];
  const all = () => true;
  assert.deepEqual(callLanguageChoices(calls, mine, all, 'en'), { spoken: ['en', 'ar', 'de'], unspoken: ['ur-PK'] });
  // Added in Settings but not downloaded, Arabic and Urdu are not offered.
  const here = (tag: string) => !['ar', 'ur'].includes(base(tag));
  assert.deepEqual(callLanguageChoices(calls, mine, here, 'en'), { spoken: ['en', 'de'], unspoken: [] });
  // The language the call is in stays, in its place, though its files are missing or it
  // is none of the user's.
  assert.deepEqual(callLanguageChoices(calls, mine, here, 'ar'), { spoken: ['en', 'ar', 'de'], unspoken: [] });
  assert.deepEqual(callLanguageChoices(calls, mine, here, 'fr'), { spoken: ['fr', 'en', 'de'], unspoken: [] });
  assert.deepEqual(callLanguageChoices(calls, [], all, 'en'), { spoken: ['en'], unspoken: [] });
});

test('a language the page has no name for is called what the device calls it, never by its code', () => {
  // As Android's web view answers: with the code, and the region's name where it has one.
  const known = (tag: string) => ({ 'en': 'English', 'en-US': 'American English', 'be': 'be', 'as-IN': 'as (India)', 'as': 'as' })[tag];
  const device = { be: 'Belarusian', 'as-IN': 'Assamese (India)', 'en-US': 'English (United States)' };
  assert.equal(nameOf('en-US', known, device), 'American English');
  assert.equal(nameOf('be', known, device), 'Belarusian');
  assert.equal(nameOf('as-IN', known, device), 'Assamese (India)');
  // Nobody knows it.
  assert.equal(nameOf('yue', known, {}), 'yue');
});
