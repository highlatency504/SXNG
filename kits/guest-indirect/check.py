import argparse
import ctypes as c
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "compat-abi"))
import check_views as views
from check_abi import HR, PTR, U32
from check_device import guid, method

SIGNATURE = "c36a797c-ec80-4f0a-8985-a7b2475082d1"
DEVICE11 = "5405c344-d457-444e-b4dd-2366e45aee39"
IUnknown = "00000000-0000-0000-c000-000000000046"
E_INVALIDARG = 0x80070057
E_NOINTERFACE = 0x80004002
E_NOTIMPL = 0x80004001


class Layout(c.Structure):
    _fields_ = [("stride", U32), ("count", U32), ("arguments", PTR), ("node_mask", U32)]


class IndirectSignatures(views.DescriptorCompute):
    def create(self, kind, stride, count=1, node=0, root=None, iid=SIGNATURE, options=None):
        arguments = (U32 * 8)(kind, 0xDEADBEEF, 0xABCDEF01, 0x8946D012, 1)
        if kind == 105 or options is not None:
            arguments[1] = options or 0
        desc = Layout(stride, count, c.addressof(arguments), node)
        factory = method(self.device, 41, HR, PTR, PTR, PTR, c.POINTER(PTR))
        signature = PTR(1)
        status = factory(self.device, c.byref(desc), root, guid(iid), c.byref(signature))
        return status & 0xFFFFFFFF, signature

    def signature_creates_and_keeps_guest_device_identity(self):
        for kind, stride in ((0, 16), (0, 32), (1, 20), (2, 12), (105, 12), (10, 12)):
            with self.subTest(kind=kind, stride=stride):
                status, signature = self.create(kind, stride)
                self.assertEqual(status, 0)
                self.own(signature)
                identity = PTR()
                query = method(signature, 0, HR, PTR, c.POINTER(PTR))
                self.assertEqual(query(signature, guid(IUnknown), c.byref(identity)), 0)
                self.assertEqual(identity.value, signature.value)
                self.assertEqual(method(identity, 2, U32)(identity), 1)
                parent = PTR()
                get_device = method(signature, 7, HR, PTR, c.POINTER(PTR))
                self.assertEqual(get_device(signature, guid(DEVICE11), c.byref(parent)), 0)
                self.assertEqual(parent.value, self.device.value)
                method(parent, 2, U32)(parent)

    def signature_rejects_malformed_and_unsupported_layouts(self):
        cases = (
            (E_INVALIDARG, (0, 12), {}),
            (E_INVALIDARG, (2, 15), {}),
            (E_INVALIDARG, (2, 16), {"count": 0}),
            (E_INVALIDARG, (0, 16), {"node": 2}),
            (E_NOTIMPL, (0, 24), {"count": 2}),
            (E_NOTIMPL, (4, 16), {}),
            (E_NOTIMPL, (105, 12), {"options": 1}),
            (E_NOTIMPL, (0, 16), {"root": self.device}),
            (E_NOINTERFACE, (0, 16), {"iid": DEVICE11}),
        )
        for expected, args, kwargs in cases:
            with self.subTest(args=args, kwargs=kwargs):
                status, signature = self.create(*args, **kwargs)
                self.assertEqual(status, expected)
                self.assertIsNone(signature.value)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    views.DIRECTORY = args.directory.resolve(strict=True)
    loader = unittest.TestLoader()
    loader.testMethodPrefix = "signature_"
    result = unittest.TextTestRunner(verbosity=2).run(loader.loadTestsFromTestCase(IndirectSignatures))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    raise SystemExit(main())
