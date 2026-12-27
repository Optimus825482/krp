import assert from 'node:assert/strict';
import test from 'node:test';
import { buildXlsxBytes, crc32, sanitizeCellText } from '../src/lib/xlsxExport.ts';

function parseStoredZip(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  assert.equal(view.getUint32(0, true), 0x04034b50, 'ZIP local header magic PK\\x03\\x04');

  let eocdOffset = -1;
  for (let i = bytes.length - 22; i >= 0; i--) {
    if (view.getUint32(i, true) === 0x06054b50) {
      eocdOffset = i;
      break;
    }
  }
  assert.ok(eocdOffset >= 0, 'ZIP EOCD record must exist');

  const count = view.getUint16(eocdOffset + 10, true);
  const cdOffset = view.getUint32(eocdOffset + 16, true);
  const decoder = new TextDecoder();
  const entries = new Map();

  let p = cdOffset;
  for (let i = 0; i < count; i++) {
    assert.equal(view.getUint32(p, true), 0x02014b50, 'Central directory signature');
    const compSize = view.getUint32(p + 20, true);
    const uncompSize = view.getUint32(p + 24, true);
    const expectedCrc = view.getUint32(p + 16, true);
    const nameLen = view.getUint16(p + 28, true);
    const extraLen = view.getUint16(p + 30, true);
    const commentLen = view.getUint16(p + 32, true);
    const localOffset = view.getUint32(p + 42, true);
    const name = decoder.decode(bytes.subarray(p + 46, p + 46 + nameLen));

    assert.equal(compSize, uncompSize, `${name} should be stored uncompressed`);
    assert.equal(view.getUint32(localOffset, true), 0x04034b50);
    const localNameLen = view.getUint16(localOffset + 26, true);
    const localExtraLen = view.getUint16(localOffset + 28, true);
    const dataStart = localOffset + 30 + localNameLen + localExtraLen;
    const data = bytes.subarray(dataStart, dataStart + uncompSize);
    assert.equal(crc32(data), expectedCrc, `CRC-32 mismatch for ${name}`);

    entries.set(name, decoder.decode(data));
    p += 46 + nameLen + extraLen + commentLen;
  }

  return entries;
}

test('buildXlsxBytes generates a valid OOXML archive with exact 121 data rows', () => {
  const headers = ['exit_wall', 'symbol', 'qty_try', 'net_pnl_try', 'exit_reason'];
  const rows = Array.from({ length: 121 }, (_, idx) => [
    `10:${String(idx % 60).padStart(2, '0')}:00`,
    `COIN${idx + 1}TRY`,
    1000 + idx,
    Number(((idx % 2 === 0 ? 1 : -1) * (idx + 0.5)).toFixed(2)),
    idx === 0 ? '=CMD|calc!A0' : 'TP',
  ]);

  const xlsx = buildXlsxBytes('Paper İşlemleri', headers, rows);
  assert.ok(xlsx instanceof Uint8Array);
  assert.equal(xlsx[0], 0x50); // P
  assert.equal(xlsx[1], 0x4b); // K
  assert.equal(xlsx[2], 0x03);
  assert.equal(xlsx[3], 0x04);

  const entries = parseStoredZip(xlsx);
  for (const required of [
    '[Content_Types].xml',
    '_rels/.rels',
    'xl/workbook.xml',
    'xl/_rels/workbook.xml.rels',
    'xl/styles.xml',
    'xl/worksheets/sheet1.xml',
  ]) {
    assert.ok(entries.has(required), `missing required OOXML entry: ${required}`);
    assert.match(entries.get(required), /^<\?xml version="1\.0" encoding="UTF-8"/);
  }

  const stylesXml = entries.get('xl/styles.xml');
  assert.ok(stylesXml.includes('<fills'), 'xl/styles.xml must include <fills>');
  assert.ok(stylesXml.includes('<borders'), 'xl/styles.xml must include <borders>');
  assert.ok(stylesXml.includes('<cellStyleXfs'), 'xl/styles.xml must include <cellStyleXfs>');
  assert.ok(stylesXml.includes('<cellStyles'), 'xl/styles.xml must include <cellStyles>');
  assert.ok(
    stylesXml.includes('<cellStyle name="Normal" xfId="0" builtinId="0"/>'),
    'xl/styles.xml must define default Normal cellStyle'
  );

  const sheetXml = entries.get('xl/worksheets/sheet1.xml');
  const rowMatches = sheetXml.match(/<row r="\d+">/g) ?? [];
  assert.equal(rowMatches.length, 122, 'expected 1 header row + 121 data rows');
  assert.ok(sheetXml.includes('<row r="122">'));
  assert.ok(sheetXml.includes('<autoFilter ref="A1:E122"/>'));
  assert.ok(sheetXml.includes('&apos;=CMD|calc!A0') || sheetXml.includes("'=CMD|calc!A0"));
  assert.ok(sheetXml.includes('<c r="C2"><v>1000</v></c>'));
  assert.ok(entries.get('xl/workbook.xml').includes('name="Paper İşlemleri"'));
});

test('sanitizeCellText neutralizes spreadsheet formula prefixes and control chars', () => {
  assert.equal(sanitizeCellText('=SUM(A1:A2)'), "'=SUM(A1:A2)");
  assert.equal(sanitizeCellText('+1+1'), "'+1+1");
  assert.equal(sanitizeCellText('-2'), "'-2");
  assert.equal(sanitizeCellText('@evil'), "'@evil");
  assert.equal(sanitizeCellText('\tleadingTab'), "'\tleadingTab");
  assert.equal(sanitizeCellText('\rleadingCR'), "'\rleadingCR");
  assert.equal(sanitizeCellText('normal\x00text'), 'normaltext');
  assert.equal(sanitizeCellText('BTCTRY'), 'BTCTRY');
});

test('buildXlsxBytes XML-escapes special characters cleanly', () => {
  const xlsx = buildXlsxBytes('A&B<C>', ['reason'], [['<script>&"test"\'']]);
  const entries = parseStoredZip(xlsx);
  const stylesXml = entries.get('xl/styles.xml');
  assert.ok(stylesXml.includes('<fills'), 'xl/styles.xml must include <fills>');
  assert.ok(stylesXml.includes('<borders'), 'xl/styles.xml must include <borders>');
  assert.ok(stylesXml.includes('<cellStyleXfs'), 'xl/styles.xml must include <cellStyleXfs>');
  assert.ok(stylesXml.includes('<cellStyles'), 'xl/styles.xml must include <cellStyles>');
  assert.ok(
    stylesXml.includes('<cellStyle name="Normal" xfId="0" builtinId="0"/>'),
    'xl/styles.xml must define default Normal cellStyle'
  );

  const sheetXml = entries.get('xl/worksheets/sheet1.xml');
  assert.ok(sheetXml.includes('&lt;script&gt;&amp;&quot;test&quot;&apos;'));
  assert.ok(entries.get('xl/workbook.xml').includes('A&amp;B&lt;C&gt;'));
});

test('buildXlsxBytes generates a valid OOXML archive with 2001 data rows and formula neutralization', () => {
  const headers = [
    'day',
    'entry_wall',
    'exit_wall',
    'symbol',
    'qty_try',
    'net_pnl_try',
    'net_pnl_pct',
    'fees_try',
    'entry_reason',
    'exit_reason',
  ];
  const total = 2001;
  const rows = Array.from({ length: total }, (_, idx) => [
    idx < 1000 ? '2026-01-10' : '2026-01-11',
    `09:${String(idx % 60).padStart(2, '0')}:00`,
    `09:${String((idx + 15) % 60).padStart(2, '0')}:00`,
    `SYM${idx + 1}TRY`,
    1000 + (idx % 500),
    Number(((idx % 3 === 0 ? 1 : -1) * (idx * 0.1 + 1)).toFixed(2)),
    Number((((idx % 3 === 0 ? 1 : -1) * (idx * 0.01 + 0.1))).toFixed(2)),
    2.01,
    idx === 0 ? '@ELIT_INJECT' : idx === 2000 ? '+HIZLI_INJECT' : 'ELİT',
    idx === 1 ? '=1+1' : idx === 2 ? '-SUM(A1:A2)' : 'TP',
  ]);

  const xlsx = buildXlsxBytes('Paper İşlemleri', headers, rows);
  const entries = parseStoredZip(xlsx);
  assert.equal(entries.size, 6, 'expected all 6 OOXML archive members');

  const stylesXml = entries.get('xl/styles.xml');
  assert.ok(stylesXml.includes('<fills'), 'xl/styles.xml must include <fills>');
  assert.ok(stylesXml.includes('<borders'), 'xl/styles.xml must include <borders>');
  assert.ok(stylesXml.includes('<cellStyleXfs'), 'xl/styles.xml must include <cellStyleXfs>');
  assert.ok(stylesXml.includes('<cellStyles'), 'xl/styles.xml must include <cellStyles>');
  assert.ok(
    stylesXml.includes('<cellStyle name="Normal" xfId="0" builtinId="0"/>'),
    'xl/styles.xml must define default Normal cellStyle'
  );

  const sheetXml = entries.get('xl/worksheets/sheet1.xml');
  const rowMatches = sheetXml.match(/<row r="\d+">/g) ?? [];
  assert.equal(rowMatches.length, total + 1, 'expected 1 header row + 2001 data rows');
  assert.ok(sheetXml.includes('<row r="1">'), 'missing header row');
  assert.ok(sheetXml.includes('<row r="2002">'), 'missing last data row r=2002');
  assert.ok(sheetXml.includes('<autoFilter ref="A1:J2002"/>'), 'autoFilter must span A1:J2002');

  // Verify formula neutralization inside the XML cells
  assert.ok(sheetXml.includes('&apos;@ELIT_INJECT') || sheetXml.includes("'@ELIT_INJECT"));
  assert.ok(sheetXml.includes('&apos;+HIZLI_INJECT') || sheetXml.includes("'+HIZLI_INJECT"));
  assert.ok(sheetXml.includes('&apos;=1+1') || sheetXml.includes("'=1+1"));
  assert.ok(sheetXml.includes('&apos;-SUM(A1:A2)') || sheetXml.includes("'-SUM(A1:A2)"));

  // Independent structural check: every row element is properly closed
  const closeMatches = sheetXml.match(/<\/row>/g) ?? [];
  assert.equal(closeMatches.length, total + 1, 'every <row> must have a matching </row>');
});
