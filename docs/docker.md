# Running the bots in Docker on Unraid

The container runs the swarm console and the bots it starts. The Minecraft server stays where it is.

## Set up

1. Put this repository in `/mnt/user/appdata/bedrock-bot`, without a `node_modules` folder: one from Windows would be used instead of the container's.
2. In that folder, copy `.env.example` to `.env` and fill it in:
   - `MC_HOST`, `MC_PORT`: the Minecraft server. Use its LAN address: `localhost` would mean the container itself.
   - `PANEL_HOSTS`: what you type in the browser to reach Unraid, its name, address or both, with a comma between. Other names are refused.
3. Let the container write there, then build and start it. This needs `docker compose` (on Unraid, the Compose Manager plugin):

```
chown -R 99:100 /mnt/user/appdata/bedrock-bot
docker compose up -d --build
```

Then open `http://<unraid>:8440`.

## Good to know

- **There's no password.** Anyone on your network can give the bots orders. Don't forward these ports to the internet.
- Each bot's own page is at `http://<unraid>:8420` and up. The links in the console say `localhost`, so they only work through an SSH tunnel; type the address instead.
- Everything the bots save (logs, queues, skins) is in `bots/`, so it survives a new container.
- `docker compose down` lets the bots say goodbye to the server first, which takes a few seconds.
- After a restart the console comes back by itself, but the bots don't rejoin until you press Start.
- Offline mode only: the server needs `online-mode=false`.

## Updating

- Code changed: `docker compose restart`.
- `package.json`, the lock file or `docker/start.js` changed: `docker compose up -d --build`.
- `.env` changed: `docker compose up -d`.

## About the image

- `node:22-slim`. `bedrock-protocol` asks for Node 24 or newer; to switch, use `docker compose build --build-arg NODE_VERSION=24`.
- The native RakNet module isn't compiled, so no build tools are needed. The bots don't use it: they connect over WebRTC with plain JavaScript. It would only be needed to find the server's version on the LAN, which doesn't work through Docker's bridge network, so `MC_VERSION` says it.
