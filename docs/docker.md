# Running the bots in Docker

The container runs the console and the bots. Your Minecraft server stays where it is. There are two ways to run it: with the ready-made image, or built from the code with Docker Compose.

## The ready-made image

`ghcr.io/flaxenbobcat/bedrock-bot` has two versions: `latest` is the normal one, and `dev` is the test version. It's for 64-bit Intel and AMD processors.

On Unraid, open the **Docker** tab, press **Add Container** and switch on the advanced view. Then fill in:

| Field | Value |
|---|---|
| Repository | `ghcr.io/flaxenbobcat/bedrock-bot:latest` |
| WebUI | `http://[IP]:[PORT:8440]/` |
| Extra Parameters | `--user 99:100` |
| A port | Container port `8440`, host port `8440` |
| A path | Container path `/data`, host path `/mnt/user/appdata/bedrock-bot` |
| A variable `MC_HOST` | Your Minecraft server's address on your network, not `localhost` |
| A variable `MC_PORT` | Your Minecraft server's port, usually `19132` |
| A variable `PANEL_HOSTS` | The name or address you type in the browser to reach the Unraid server, with commas between several |

Then open `http://<unraid>:8440`. To update, press **Check for Updates** on the Docker tab, then **apply update**.

## Built from the code

These steps are for Unraid; elsewhere only the folders differ. You need `docker compose`. On Unraid, that's the Compose Manager plugin.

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
- If the page only says **Wrong address**, add the address you typed to `PANEL_HOSTS`.
- The server needs `online-mode=false`.
- When the container stops, the bots leave the server. When it starts again, they come back and go on with what they were doing.
- For more settings, put a `config.json` in `BOT_DIR`. The [README](../README.md#settings) lists them. The server's address always comes from `MC_HOST` and `MC_PORT`.

## Updating a copy built from the code

Replace the files with the new version, then run `docker compose up -d --build` in the `docker` folder.

If `docker-compose.yml` was still at the top of your copy, run `docker compose down` there before you update. Then move your `.env` into the `docker` folder and delete the old `docker-compose.yml`. Your bots' files stay where they are.

To stop everything, run `docker compose down` in the `docker` folder.
