"""Type-check applications using the public 2.0 API."""
from datetime import datetime
from typing import assert_type

import plasmite
from plasmite import aio


def sync_example(start: datetime) -> None:
    with plasmite.open("events", create=True) as pool, pool.follow(since=start) as reader:
        assert_type(pool.feed({"hello": "world"}, durability="flush"), plasmite.Receipt | None)
        message = next(reader)
        assert_type(message, plasmite.Message)
        assert_type(message.data, dict[str, object])
        assert_type(message.meta, plasmite.MessageMeta)
        assert_type(message.datetime, datetime)
        assert_type(reader.get(timeout=0.01), plasmite.Message | None)
    with plasmite.Client() as client:
        assert_type(client.list_pools(), list[plasmite.PoolInfo])


async def async_example() -> None:
    async with aio.open("events", create=True) as pool, pool.follow() as reader:
        assert_type(await pool.feed({"hello": "world"}), plasmite.Receipt | None)
        assert_type(await anext(reader), plasmite.Message)
        assert_type(await reader.get(timeout=0.01), plasmite.Message | None)
        assert_type((await pool.info())["file_size"], int)
    async with await aio.open("udp://127.0.0.1:9701/events") as pool:
        assert_type(pool, aio.Pool)
