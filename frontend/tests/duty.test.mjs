import assert from 'node:assert/strict'
import test from 'node:test'
import { dutySnapshot, quotaImpact } from '../src/components/duty.ts'

const overview = {
  config: { rotation: true },
  current: { at: 10, ranges: { a: [[10, 30]], b: [[0, 10]], c: [], d: [], e: [] } },
  availability: { a: { blocked: '额度耗尽' }, b: {}, c: {}, d: { blocked: '额度暂停' }, e: { capacity: { usedSlots: 1, totalSlots: 1 } } },
}
test('quota, rest and concurrent use stay distinct at shift boundaries', () => {
  const view = dutySnapshot(overview)
  assert.equal(view.resting, 1)
  assert.equal(view.duty, 4)
  assert.equal(view.quota, 1)
  assert.equal(view.states.get('a').reason, '额度耗尽')
  assert.deepEqual([...view.ready], ['b', 'c'])
  assert.deepEqual(quotaImpact(view, ['a', 'b', 'b', 'e', 'other'].map(id => ({ id }))), { before: 2, after: 1 })
  assert.equal(dutySnapshot({ ...overview, config: { rotation: false } }).resting, 0)
  assert.equal(dutySnapshot({ ...overview, availability: null }).unknown, 4)
})
