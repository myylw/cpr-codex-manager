import assert from 'node:assert/strict'
import test from 'node:test'
import { buildTimeline, detailRanges, shade } from '../src/components/historyTimeline.ts'

const H = 3600000
const start = Date.parse('2026-11-30T00:00:00+08:00')
const at = h => start + h * H
function sample(h, w, status = 'pass', width = 3) {
  return {
    status,
    method: 'candy',
    elapsed: 1300,
    at: at(h),
    window: w == null ? undefined : [at(w), width, 0, false],
  }
}

test('random checks in adjacent cycles are not gaps, rest never inherits a pass', () => {
  const data = [sample(0.5, 0), sample(5.5, 3), sample(9.25, 9), sample(12.25, 12, 'miss'), sample(14, null), sample(15.5, 15), sample(21.5, 21)]
  const gaps = [[at(6), at(9), 'quota'], [at(18), at(21), 'rest']]
  for (const days of [1, 2, 7, 14, 30]) {
    const cells = buildTimeline(data, gaps, at(24), days)
    assert.deepEqual(cells.flatMap(c => c.samples), data)
    assert.equal(cells.reduce((sum, c) => sum + c.end - c.start, 0), days * 24 * H)
    assert.equal(cells.reduce((sum, c) => sum + c.judged, 0), 7)
    assert.equal(cells.reduce((sum, c) => sum + c.passed, 0), 6)
    assert.deepEqual(cells.flatMap(c => c.gaps), gaps)
    if (days <= 2) {
      const last = cells.slice(-8)
      assert.deepEqual(last.map(c => (c.end - c.start) / H), Array.from({ length: 8 }).fill(3))
      assert.equal(last[2].peak, undefined)
      assert.equal(last[6].peak, undefined)
      assert.equal(last[4].judged, 2)
      assert.match(shade(last[4]), /middle/)
    }
  }
})

test('mixed intervals, true edges, clipped windows and a single legacy sample', () => {
  const data = [sample(0.1, 0, 'pass', 6), sample(6, 6), sample(9.5, 9), sample(12.5, null), sample(23, 21)]
  const cells = buildTimeline(data, [], at(24), 1)
  assert.equal(cells[0].end, at(6))
  assert.equal(cells[1].start, at(6))
  assert.equal(cells[1].samples[0].at, at(6))
  assert.equal(cells[3].end, at(13))
  assert.equal(cells[4].samples.length, 0)
  const shifted = buildTimeline(data, [], at(23), 1)
  assert.deepEqual(shifted.flatMap(c => c.samples), data)
  assert.equal(shifted.at(-1).end, at(23))
  assert.equal(shifted.at(-1).samples.length, 1)
})
test('errors do not lower the pass rate or hide behind a green aggregate', () => {
  const rows = [sample(0.4, 0), sample(3.5, 3, 'error'), sample(6.5, 6, 'unknown')]
  const day = buildTimeline(rows, [], at(24), 30).at(-1)
  assert.equal(shade(day), 'var(--on)')
  assert.equal(day.issue, true)
  assert.equal(day.judged, 1)
  assert.equal(day.peak.status, 'error')
  assert.equal(shade(buildTimeline(rows.slice(1), [], at(24), 30).at(-1)), undefined)
})
test('multi-day cycles still obey the one-day detail API limit', () => {
  const rows = [sample(0.5, 0, 'pass', 168), sample(22, null), sample(24.5, null), sample(156, null)]
  const cells = buildTimeline(rows, [], at(168), 7)
  assert.equal(cells.length, 1)
  const chunks = detailRanges(cells[0].samples)
  assert.ok(chunks.every(([a, b]) => b > a && b - a <= 24 * H))
  assert.ok(rows.every(r => chunks.filter(([a, b]) => r.at > a && r.at <= b).length === 1))
})
