"""Exercise Plasmite's two stdio protocol paths using the published MCP SDK."""
import argparse
import asyncio
from pathlib import Path
from tempfile import TemporaryDirectory

from mcp import Client, StdioServerParameters


async def run(binary: Path) -> None:
    with TemporaryDirectory() as directory:
        server = StdioServerParameters(
            command=str(binary.resolve()), args=["--dir", directory, "mcp", "--source", "sdk-smoke"]
        )
        for mode in ("auto", "2026-07-28", "legacy"):
            async with Client(server, mode=mode, read_timeout_seconds=5) as client:
                expected = "2025-11-25" if mode == "legacy" else "2026-07-28"
                assert client.session.protocol_version == expected
                tools = await client.list_tools()
                assert any(tool.name == "plasmite_feed" for tool in tools.tools)
                pool = f"sdk-{mode}"
                fed = await client.call_tool(
                    "plasmite_feed", {"pool": pool, "create": True, "data": {"proof": mode}}
                )
                assert fed.structured_content["seq"] == 1
                fetched = await client.call_tool("plasmite_fetch", {"pool": pool})
                message = fetched.structured_content["messages"][0]
                assert message["data"]["proof"] == mode
                assert message["meta"]["source"] == "sdk-smoke"
                assert "time" not in message
                followed = await client.call_tool(
                    "plasmite_follow", {"pool": pool, "since": 1, "count": 1, "timeout_ms": 500}
                )
                assert followed.structured_content["messages"] == [message]
                resource = await client.read_resource(f"plasmite:///pools/{pool}")
                assert resource.contents[0].mime_type == "application/json"
                prompts = await client.list_prompts()
                assert [prompt.name for prompt in prompts.prompts] == ["coordinate", "catch_up", "setup"]
                prompt = await client.get_prompt("coordinate", {"pool": pool})
                assert f"`{pool}` pool" in prompt.messages[0].content.text
                setup = await client.get_prompt("setup")
                assert "docs/setup-with-an-agent.md" in setup.messages[0].content.text
                assert "plasmite_follow" in setup.messages[0].content.text
                print(f"{mode}: tools/list, feed, fetch, follow, resources/read and prompts passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    asyncio.run(run(parser.parse_args().binary))
