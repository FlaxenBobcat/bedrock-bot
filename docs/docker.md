# Running the bots in Docker

The container runs the console and the bots. Your Minecraft server stays where it is. These steps are for Unraid; elsewhere only the folders differ.

## Set up

You need `docker compose`. On Unraid, that's the Compose Manager plugin.

1. Put this whole repository somewhere on the server, such as `/mnt/user/appdata/bedrock-bot-source`.
2. In its `docker` folder, copy `.env.example` to `.env` and fill in:
   - `MC_HOST` and `MC_PORT`: your Minecraft server's address on your network, not `localhost`.
   - `PANEL_HOSTS`: the name or address you type in the browser to reach this server. Separate several with commas.
   - `BOT_DIR`: where logs, queues and skins are kept.
3. Give `BOT_DIR` to the user the container runs as, and start it from the `docker` folder:

```
mkdir -p /mnt/user/appdata/bedrock-bot
chown -R 99:100 /mnt/user/appdata/bedrock-bot
cd /mnt/user/appdata/bedrock-bot-source/docker
docker compose up -d --build
```

Then open `http://<unraid>:8440`.

## Good to know

- **There's no password.** Anyone on your network can give the bots orders. Don't forward this port to the internet.
- The server needs `online-mode=false`.
- When the container stops, the bots leave the server. When it starts again, they come back and go on with what they were doing.
- For more settings, put a `config.json` in `BOT_DIR`. The [README](../README.md#settings) lists them. The server's address always comes from `.env`.

## Coming from the JavaScript version

- The code and the bots' files are now in separate folders. Put the code in a new folder, as above, and let `BOT_DIR` name the old one. The bots keep their logs, queues and skins.
- `MC_VERSION` is no longer needed.
- Only port 8440 is used. Each bot's own page is behind it too.
- Choose again in the console who may give orders in game chat. That list doesn't come along.

## Updating

Replace the files with the new version, then run `docker compose up -d --build` in the `docker` folder.

If `docker-compose.yml` was still at the top of your copy, run `docker compose down` there before you update. Then move your `.env` into the `docker` folder and delete the old `docker-compose.yml`. Your bots' files stay where they are.

To stop everything, run `docker compose down` in the `docker` folder.
