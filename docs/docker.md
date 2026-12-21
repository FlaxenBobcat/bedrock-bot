# Running the bots in Docker on Unraid

The container runs the console and the bots. Your Minecraft server stays where it is.

## Set up

You need `docker compose`. On Unraid, that's the Compose Manager plugin.

1. Put this repository in `/mnt/user/appdata/bedrock-bot`. Leave out the `node_modules` folder if you have one.
2. In that folder, copy `.env.example` to `.env` and fill in:
   - `MC_HOST` and `MC_PORT`: your Minecraft server's address on your network, not `localhost`.
   - `PANEL_HOSTS`: the name or address you type in the browser to reach Unraid. Separate several with commas.
3. Build and start it:

```
cd /mnt/user/appdata/bedrock-bot
chown -R 99:100 .
docker compose up -d --build
```

Then open `http://<unraid>:8440`.

## Good to know

- **There's no password.** Anyone on your network can give the bots orders. Don't forward these ports to the internet.
- The server needs `online-mode=false`.
- Logs, queues and skins are saved in the `bots` folder.
- After a restart, press **Start bots** in the console to bring the bots back.
- Links to a bot's own page say `localhost`. Replace that with your Unraid address.

## Updating

Replace the files with the new version, then run `docker compose up -d --build`.

To stop everything, run `docker compose down`.
