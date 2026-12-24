# Running the bots in Docker

The container runs the console and the bots. Your Minecraft server stays where it is. There are two ways to run it: with the ready-made image, or built from the code with Docker Compose.

## The ready-made image

`ghcr.io/flaxenbobcat/bedrock-bot` has two versions: `latest` is the normal one, and `dev` is the test version. It's for 64-bit Intel and AMD processors.

On Unraid:

1. Open a terminal and run this, which adds the form for the bots:

```
wget -O /boot/config/plugins/dockerMan/templates-user/my-bedrock-bot.xml https://raw.githubusercontent.com/FlaxenBobcat/bedrock-bot/main/docker/unraid/bedrock-bot.xml
```

2. On the **Docker** tab, press **Add Container** and choose `bedrock-bot` under **Template**.
3. Press **Apply**.
4. Open `http://<unraid>:8440` and enter your Minecraft server's address. Use its address on your network, not `127.0.0.1`, even if it runs on the same machine.

To update, press **Check for Updates** on the Docker tab, then **apply update**.

## Built from the code

These steps are for Unraid; elsewhere only the folders differ. You need `docker compose`. On Unraid, that's the Compose Manager plugin.

1. Put this whole repository somewhere on the server, such as `/mnt/user/appdata/bedrock-bot-source`.
2. In its `docker` folder, copy `.env.example` to `.env` and fill in:
   - `BOT_DIR`: where logs, queues and skins are kept.
   - `MC_HOST` and `MC_PORT`: your Minecraft server's address on your network. Leave `MC_HOST` empty to set it in the console instead.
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
- The page opens under addresses on a home network, such as `192.168.1.5`, `tower` or `tower.local`. If it only says **Wrong address**, put the name you typed in a variable called `PANEL_HOSTS`.
- The server needs `online-mode=false`.
- When the container stops, the bots leave the server. When it starts again, they come back and go on with what they were doing.
- For more settings, put a `config.json` in `BOT_DIR`. The [README](../README.md#settings) lists them. If `MC_HOST` is set, the server's address comes from there and can't be changed in the console.

## Updating a copy built from the code

Replace the files with the new version, then run `docker compose up -d --build` in the `docker` folder.

If `docker-compose.yml` was still at the top of your copy, run `docker compose down` there before you update. Then move your `.env` into the `docker` folder and delete the old `docker-compose.yml`. Your bots' files stay where they are.

To stop everything, run `docker compose down` in the `docker` folder.
