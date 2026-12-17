import assert from 'node:assert/strict';
import { test } from 'node:test';
import { SpokenReply, goesOnFrom, sentencesFrom, talkedOver, withoutEcho, words } from '../src/call.ts';

test('a sentence is said once it is whole, and a mark at the end waits', () => {
  assert.deepEqual(sentencesFrom('It is 5 pm. The shop', 0), { sentences: ['It is 5 pm.'], next: 11 });
  assert.deepEqual(sentencesFrom('The price is 3.', 0).sentences, []);
  assert.deepEqual(sentencesFrom('The price is 3.5 euros. ', 0).sentences, ['The price is 3.5 euros.']);
  assert.deepEqual(sentencesFrom('He said "yes." Then', 0).sentences, ['He said "yes."']);
  assert.deepEqual(sentencesFrom('- milk\n- bread\n', 0).sentences, ['- milk', '- bread']);
  assert.deepEqual(sentencesFrom('ساعت پنج است. فردا؟ بله', 0).sentences, ['ساعت پنج است.', 'فردا؟']);
  assert.deepEqual(sentencesFrom('الساعة الخامسة. ', 0).sentences, ['الساعة الخامسة.']);
});

test('the answer is said sentence by sentence as it streams, and the final reply adds the rest', () => {
  const reply = new SpokenReply();
  assert.deepEqual(reply.stream('Calls work'), []);
  assert.deepEqual(reply.stream('Calls work both ways. You can'), ['Calls work both ways.']);
  assert.deepEqual(reply.stream('Calls work both ways. You can talk. Say'), ['You can talk.']);
  assert.deepEqual(reply.finish('Calls work both ways. You can talk. Say goodbye.'), ['Say goodbye.']);
  // Once finished, nothing more of it is said.
  assert.deepEqual(reply.stream('Calls work both ways. You can talk. Say goodbye. More. '), []);
});

test('a sentence with an emoji, said as it streamed, is not said again', () => {
  const reply = new SpokenReply();
  assert.deepEqual(reply.stream('Great news 🎉. The meeting'), ['Great news 🎉.']);
  assert.deepEqual(reply.finish('Great news 🎉. The meeting moved to 3pm.'), ['The meeting moved to 3pm.']);
});

test('a final reply that says something else is said whole', () => {
  const reply = new SpokenReply();
  reply.stream('I have sent it. ');
  assert.deepEqual(reply.finish('I could not send the email.'), ['I could not send the email.']);
  const unspoken = new SpokenReply();
  assert.deepEqual(unspoken.finish('Done. It is in Notes'), ['Done.', 'It is in Notes']);
});

test('a tool run starts the stream again without saying the earlier sentences twice', () => {
  const reply = new SpokenReply();
  assert.deepEqual(reply.stream('Let me check. '), ['Let me check.']);
  assert.deepEqual(reply.stream(''), []);
  assert.deepEqual(reply.stream('It is sunny. Tomorrow'), ['It is sunny.']);
  assert.deepEqual(reply.finish('It is sunny. Tomorrow too.'), ['Tomorrow too.']);
});

test('one progress line is said, and only before the answer', () => {
  const reply = new SpokenReply();
  assert.equal(reply.progress('Checking your documents…'), 'Checking your documents…');
  assert.equal(reply.progress('Reading a source…'), null);
  const answered = new SpokenReply();
  answered.stream('Yes. ');
  assert.equal(answered.progress('Checking…'), null);
});

test('a muted reply says nothing more', () => {
  const reply = new SpokenReply();
  reply.stream('One. ');
  reply.muted = true;
  assert.deepEqual(reply.stream('One. Two. '), []);
  assert.equal(reply.progress('Checking…'), null);
  assert.deepEqual(reply.finish('One. Two.'), []);
});

test('spacing does not hide that the reply goes on from what was said', () => {
  assert.equal(goesOnFrom('A  b.\nC.', 'A b. '), 5);
  assert.equal(goesOnFrom('A c.', 'A b.'), null);
  // An emoji is one character, two UTF-16 units.
  assert.equal(goesOnFrom('Great news 🎉. Moved to 3pm.', 'Great news 🎉. '), 14);
  assert.equal(goesOnFrom('Great news 🎊.', 'Great news 🎉.'), null);
});

test('PR3 hearing its own voice is not the user talking over it', () => {
  const spoken = 'Calls work both ways. You can talk while I answer.';
  assert.equal(talkedOver('calls work both', spoken), false);
  assert.equal(talkedOver('You can talk wait', spoken), false);
  assert.equal(talkedOver('You can talk wait what', spoken), true);
  assert.equal(talkedOver('stop please', spoken), true);
  // One stray word, an echo misheard or a noise before PR3 says anything, is not the
  // user cutting in; the microphone button still is.
  assert.equal(talkedOver('stop', spoken), false);
  assert.equal(talkedOver('flights', ''), false);
  assert.equal(talkedOver('', spoken), false);
  assert.equal(withoutEcho('you can talk wait what about tomorrow', spoken), 'wait what about tomorrow');
  assert.equal(withoutEcho('calls work', spoken), '');
});

test('Persian and Arabic words compare without vowel marks or letter variants', () => {
  assert.deepEqual(words('كتابي، كِتابی!'), ['کتابی', 'کتابی']);
  assert.equal(talkedOver('مرحبًا', 'مرحبا بك.'), false);
  assert.equal(talkedOver('صبر کن', 'ساعت پنج است.'), true);
});
