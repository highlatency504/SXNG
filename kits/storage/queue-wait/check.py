import argparse
import faulthandler
from pathlib import Path
import random
import sys
import threading
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import abi
import check as storage
from abi import AUTO_SUBMIT_DISABLED, MEMORY_SOURCE, NORMAL, OK, PENDING, REALTIME
from check import MIB, StorageCase, Target, copy, noise, read, until

ALL = (1 << 64) - 1


class CopyQueue:
    def __init__(self, deferred):
        self.deferred = deferred
        self.waiting = []
        self.copies = {}

    def execute(self, value, target):
        captured = None if self.deferred else target.data()
        self.waiting.append((value, target, captured))

    def signal(self, value):
        while self.waiting and self.waiting[0][0] <= value:
            wanted, target, captured = self.waiting.pop(0)
            self.copies[wanted] = target.data() if captured is None else captured


class QueueWaitCheck(StorageCase):
    def blocked(self, queue, file, tag=0):
        target = Target(16)
        unlock = self.lock(file, 0, 16)
        queue.enqueue(read(file, 0, 16, target, tag=tag))
        return target, unlock

    def test_q01_work_behind_a_fence_reads_completed_data(self):
        content = noise(8 * MIB, 11)
        file, queue, fence = self.file(content), self.queue(), abi.Fence()
        deferred, eager = CopyQueue(True), CopyQueue(False)
        fence.on_signal = lambda value: (deferred.signal(value), eager.signal(value))
        first, unlock = self.blocked(queue, file)
        queue.signal(fence.pointer, 1)
        ranges = [(16 + index * 700_001, 1 + index * 90_001) for index in range(10)]
        targets = [first]
        for value, (offset, size) in enumerate(ranges, 2):
            targets.append(Target(size))
            queue.enqueue(read(file, offset, size, targets[-1]))
            queue.signal(fence.pointer, value)
        for value, target in enumerate(targets, 1):
            deferred.execute(value, target)
            eager.execute(value, target)
        before = [target.data() for target in targets]
        queue.submit()
        time.sleep(0.02)
        self.assertEqual((fence.values, deferred.copies), ([], {}), "a stalled read holds every later signal")
        unlock()
        until(lambda: len(fence.values) == len(targets))
        self.assertEqual(fence.values, list(range(1, len(targets) + 1)))
        wanted = [content[:16], *(content[offset:offset + size] for offset, size in ranges)]
        self.assertEqual([deferred.copies[value] for value in fence.values], wanted)
        self.assertEqual([eager.copies[value] for value in fence.values], before,
                         "work captured at submission keeps the earlier bytes")

    def test_q02_masks_select_exact_requests(self):
        content = noise(4096, 12)
        tags = [0, 1, 0x1100, 0x1101, 0x1200, 0xFF00_0000_0000_1100, ALL]
        for mask, value in ((0xFF00, 0x1100), (ALL, 1), (ALL, 0), (0, 0), (0, 1), (0xFF, 0x100), (1 << 63, 1 << 63)):
            with self.subTest(mask=hex(mask), value=hex(value)):
                file, queue, statuses = self.file(content), self.queue(options=AUTO_SUBMIT_DISABLED), self.statuses(8)
                targets = [Target(256) for _ in tags]
                for index, (tag, target) in enumerate(zip(tags, targets)):
                    queue.enqueue(read(file, index * 256, 256, target, tag=tag))
                    queue.status(statuses, index)
                blank = targets[0].data()
                queue.cancel(mask, value)
                self.assertEqual(self.finish(queue, statuses, 7), OK)
                self.assertEqual([statuses.result(index) for index in range(7)], [OK] * 7)
                for index, (tag, target) in enumerate(zip(tags, targets)):
                    wanted = blank if tag & mask == value else content[index * 256:(index + 1) * 256]
                    self.assertEqual(target.data(), wanted, hex(tag))
                self.assertEqual(queue.error().count, 0)

    def test_q03_cancelled_entries_keep_their_position(self):
        file, queue, fence, statuses = self.file(noise(4096)), self.queue(), abi.Fence(), self.statuses(3)
        _, unlock = self.blocked(queue, file, tag=1)
        queue.status(statuses, 0)
        queue.enqueue(read(file, 64, 64, Target(64), tag=2))
        queue.status(statuses, 1)
        queue.signal(fence.pointer, 5)
        slots = queue.info().empty_slots
        queue.submit()
        queue.cancel(ALL, 2)
        time.sleep(0.02)
        self.assertEqual([statuses.result(index) for index in range(2)], [PENDING, PENDING])
        self.assertEqual((fence.values, queue.info().empty_slots), ([], slots), "a cancelled entry retires in order")
        unlock()
        until(lambda: fence.values == [5])
        self.assertEqual([statuses.result(index) for index in range(2)], [OK, OK])
        until(lambda: queue.info().empty_slots == slots + 5)

    def test_q04_cancellation_releases_a_stalled_read(self):
        file, queue, fence = self.file(noise(4096)), self.queue(), abi.Fence()
        self.blocked(queue, file, tag=7)
        after = Target(32)
        queue.enqueue(read(file, 64, 32, after))
        queue.signal(fence.pointer, 1)
        retries = storage.FACTORY.stats().storage_retries
        queue.submit()
        until(lambda: storage.FACTORY.stats().storage_retries > retries)
        queue.cancel(ALL, 7)
        until(lambda: fence.values == [1])
        self.assertEqual(after.data(), noise(4096)[64:96])
        self.assertEqual(self.finish(queue), OK)
        self.assertEqual(queue.error().count, 0, "a cancelled read reports no failure")

    def test_q05_cancellation_stays_in_its_queue_and_moment(self):
        content = noise(4096, 13)
        file = self.file(content)
        first, second = self.queue(options=AUTO_SUBMIT_DISABLED), self.queue(options=AUTO_SUBMIT_DISABLED)
        cancelled, other, later = Target(64), Target(64), Target(64)
        first.enqueue(read(file, 0, 64, cancelled, tag=9))
        second.enqueue(read(file, 0, 64, other, tag=9))
        blank = cancelled.data()
        first.cancel(ALL, 9)
        first.enqueue(read(file, 64, 64, later, tag=9))
        self.assertEqual([self.finish(first), self.finish(second)], [OK, OK])
        self.assertEqual((cancelled.data(), other.data(), later.data()), (blank, content[:64], content[64:128]))
        first.cancel(ALL, 9)
        self.assertEqual((later.data(), first.error().count), (content[64:128], 0), "completed work is not affected")

    def test_q06_cancellation_keeps_earlier_failures(self):
        file, queue, statuses = self.file(noise(4096)), self.queue(options=AUTO_SUBMIT_DISABLED), self.statuses(4)
        queue.enqueue(read(file, 0, 0, Target(16), tag=1))
        queue.enqueue(read(file, 0, 16, Target(16), tag=2))
        queue.status(statuses, 0)
        queue.enqueue(read(file, 0, 0, Target(16), tag=2))
        queue.status(statuses, 1)
        queue.cancel(ALL, 2)
        self.assertEqual(self.finish(queue, statuses, 2), OK)
        self.assertEqual(statuses.result(0), abi.INVALID_ARGUMENT)
        self.assertEqual(statuses.result(1), abi.INVALID_ARGUMENT, "an invalid request failed when it was enqueued")
        record = queue.error()
        self.assertEqual((record.count, record.first.detail.request.tag), (2, 1))

    def test_q07_closing_completes_cancelled_and_stalled_work(self):
        file, queue, fence = self.file(noise(4096)), self.queue(), abi.Fence()
        self.blocked(queue, file, tag=3)
        for value in range(1, 40):
            queue.enqueue(read(file, 64, 16, Target(16), tag=3))
            queue.signal(fence.pointer, value)
        queue.cancel(ALL, 3)
        started = time.monotonic()
        queue.close()
        self.assertLess(time.monotonic() - started, 5)
        self.assertEqual(fence.values, list(range(1, 40)))

    def test_q08_random_interleavings(self):
        seed = random.randrange(1 << 32)
        picker = random.Random(seed)
        content = noise(2 * MIB, 14)
        file = self.file(content)
        for source in (abi.FILE_SOURCE, MEMORY_SOURCE):
            with self.subTest(source=source, seed=seed):
                queue = self.queue(source, 256, REALTIME if source == MEMORY_SOURCE else NORMAL)
                fence, visible, entries = abi.Fence(), {}, {}

                def observe(value):
                    target, offset, size = entries[value]
                    visible[value] = target.data() == content[offset:offset + size]

                fence.on_signal = observe
                cancelled = [picker.randrange(8) for _ in range(20)]
                stop = threading.Event()

                def cancel():
                    for tag in cancelled:
                        queue.cancel(ALL, 0x100 | tag)
                        if stop.wait(0.001):
                            return

                worker = threading.Thread(target=cancel)
                worker.start()
                safe = []
                for value in range(1, 601):
                    size = picker.choice((1, 100, 4096, 65_537))
                    offset = picker.randrange(len(content) - size)
                    target, cancellable = Target(size), picker.random() < 0.5
                    tag = 0x100 | picker.randrange(8) if cancellable else picker.randrange(8)
                    entries[value] = target, offset, size
                    if source == MEMORY_SOURCE:
                        queue.enqueue(copy(content[offset:offset + size], target, tag=tag))
                    else:
                        queue.enqueue(read(file, offset, size, target, tag=tag))
                    queue.signal(fence.pointer, value)
                    if not cancellable:
                        safe.append(value)
                    if picker.random() < 0.1:
                        queue.submit()
                self.assertEqual(self.finish(queue), OK)
                stop.set()
                worker.join()
                self.assertEqual(fence.values, list(range(1, 601)))
                self.assertTrue(all(visible[value] for value in safe), "uncancelled bytes are visible at their signal")
                self.assertEqual(queue.error().count, 0)
                for target, _, _ in entries.values():
                    target.data()


def main():
    parser = argparse.ArgumentParser(description="Verify ordering and cancellation behind DirectStorage fences")
    parser.add_argument("directory", type=Path)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--timeout", type=int, default=120)
    options = parser.parse_args()
    faulthandler.dump_traceback_later(options.timeout, exit=True)
    library = abi.c.WinDLL(str(options.directory.resolve() / "xcrdapi.dll"))
    storage.FACTORY = abi.Factory(library)
    for _ in range(options.repeat):
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(QueueWaitCheck)
        if not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful():
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
