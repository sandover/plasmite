"""Thin benchmark-only ctypes adapter for the additive owned-view ABI.

This measures the C boundary, not the proposed compiled Python extension.
"""
import ctypes as c
import json


class ViewABI:
    def __init__(self, module):
        self.module = module
        self.lib = module._LIB
        error = c.POINTER(c.POINTER(module.pls_error_t))
        owner = c.POINTER(c.c_void_p)
        pool = c.POINTER(module.pls_pool_t)
        self.lib.pls_internal_pool_feed_json_view.argtypes = [pool, c.c_char_p, c.c_size_t,
                                                        c.POINTER(module.pls_feed_options_t), owner, error]
        self.lib.pls_internal_pool_feed_json_view.restype = c.c_int
        self.lib.pls_internal_pool_feed_view.argtypes = [pool, c.c_void_p, c.c_void_p, c.c_void_p, owner, c.c_void_p, error]
        self.lib.pls_internal_pool_feed_view.restype = c.c_int
        for name in ['pls_message_seq', 'pls_message_time']:
            function = getattr(self.lib, name)
            function.argtypes = [c.c_void_p]
            function.restype = c.c_uint64
        self.lib.pls_message_release.argtypes = [c.c_void_p]
        self.lib.pls_message_release.restype = None

    def checked(self, function, *arguments):
        output = c.c_void_p()
        error = c.POINTER(self.module.pls_error_t)()
        if function(*arguments, c.byref(output), c.byref(error)) != 0:
            raise self.module._take_error(error)
        return output

    def from_bytes(self, payload):
        legacy = getattr(self.lib, 'pls_view_from_lite3', None)
        if legacy is None:
            raise RuntimeError('This binary benchmark needs a pre-2.0 library with Lite3 support.')
        legacy.argtypes = [c.c_char_p, c.c_size_t, c.c_uint64, c.c_uint64,
                           c.POINTER(c.c_void_p), c.POINTER(c.POINTER(self.module.pls_error_t))]
        legacy.restype = c.c_int
        return self.checked(legacy, payload, len(payload), 1, 1)

    def receipt(self, owner):
        try:
            return self.module.FeedReceipt(self.lib.pls_message_seq(owner),
                                             self.lib.pls_message_time(owner))
        finally:
            self.lib.pls_message_release(owner)

    def append(self, pool, value):
        payload = json.dumps(value).encode('utf-8')
        return self.receipt(self.checked(self.lib.pls_internal_pool_feed_json_view,
                            pool._ptr, payload, len(payload), None))

    def forward(self, pool, owner):
        output = c.c_void_p()
        error = c.POINTER(self.module.pls_error_t)()
        if self.lib.pls_internal_pool_feed_view(
            pool._ptr, owner, None, None, c.byref(output), None, c.byref(error)
        ) != 0:
            raise self.module._take_error(error)
        return self.receipt(output)
