import assert from 'node:assert/strict';
import { test } from 'node:test';
import { photoCommand } from '../src/photos.ts';

test('an explicit command can start local photo selection before attaching files', () => {
  for (const text of ['/excel', '/photos-to-excel', 'I want to turn pictures into an Excel file', 'Photos to Excel', 'Convert this picture into Excel',
    'Can you create a spreadsheet from these screenshots?', 'Please extract these images to .xlsx']) {
    assert.ok(photoCommand(text, false), text);
  }
});

test('attached photos permit a short request while unrelated questions stay out of conversion', () => {
  for (const text of ['Convert to Excel', 'XLSX', 'Extract the numbers into a spreadsheet']) {
    assert.ok(photoCommand(text, true), text);
    assert.equal(photoCommand(text, false), false, text);
  }
  for (const text of ['How do I use Excel?', 'How can I add photos to Excel?', '/excellent', 'Explain an image']) {
    assert.equal(photoCommand(text, false), false, text);
  }
  for (const text of ['search for this', 'Can you read images in Excel?', 'What is Excel?',
    'Convert this Excel workbook to photos', 'Please save this spreadsheet as an image']) {
    assert.equal(photoCommand(text, true), false, text);
    assert.equal(photoCommand(text, false), false, text);
  }
});
