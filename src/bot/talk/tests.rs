//! How players really talk, and what each sentence should become. Written before the parser.
//!
//! Orders are written as they would be typed, one after another. "@me" is whoever spoke, "@home" the home chest,
//! "fetch" gets what's missing up to so many. "?why" and the like are questions about the bot.

use std::sync::Arc;

use super::*;
use crate::bot::bag::Names;
use crate::bot::planner::Planner;

const SENTENCES: &[(&str, &str)] = &[
    // Getting and bringing.
    ("get me some wood", "fetch log 16; give log 16 @me"),
    ("can you get me some wood please", "fetch log 16; give log 16 @me"),
    ("grab some wood", "get log 16"),
    ("get wood", "get log 16"),
    ("bring me wood", "fetch log 16; give log 16 @me"),
    ("i need wood", "fetch log 16; give log 16 @me"),
    ("I need some planks", "fetch planks 16; give planks 16 @me"),
    ("can i have 12 planks?", "fetch planks 12; give planks 12 @me"),
    ("could you fetch me a stack of cobble", "fetch cobblestone 64; give cobblestone 64 @me"),
    ("get me two stacks of dirt", "fetch dirt 128; give dirt 128 @me"),
    ("get me a dozen torches", "fetch torch 12; give torch 12 @me"),
    ("i want a few apples", "fetch apple 4; give apple 4 @me"),
    ("get me some water", "fetch water_bucket 1; give water_bucket 1 @me"),
    ("bring me a bucket of lava", "fetch lava_bucket 1; give lava_bucket 1 @me"),
    ("get me a couple of buckets", "fetch bucket 2; give bucket 2 @me"),
    ("gather food", "food"),
    ("get some food please", "food"),
    ("go find some food", "food"),
    ("stock up on food", "food"),
    ("get 5 food", "get cooked_meat 5"),
    ("get some food and bring it here", "fetch cooked_meat 8; give cooked_meat 8 @me"),
    ("get some food from the chest", "take cooked_meat 64"),
    ("gimme some food", "fetch cooked_meat 8; give cooked_meat 8 @me"),
    ("im hungry", "fetch cooked_meat 8; give cooked_meat 8 @me"),
    ("bring me a steak", "fetch cooked_beef 1; give cooked_beef 1 @me"),
    ("get me steak", "fetch cooked_beef 8; give cooked_beef 8 @me"),
    ("i need iron", "fetch iron_ingot 8; give iron_ingot 8 @me"),
    ("get me some iron ore", "fetch raw_iron 8; give raw_iron 8 @me"),
    ("get me diamonds", "fetch diamond 3; give diamond 3 @me"),
    ("make me a pick", "fetch stone_pickaxe 1; give stone_pickaxe 1 @me"),
    ("make me an iron pickaxe", "fetch iron_pickaxe 1; give iron_pickaxe 1 @me"),
    ("craft a chest", "get chest 1"),
    ("get me oak wood", "fetch oak_log 16; give oak_log 16 @me"),
    ("get some birch logs", "get birch_log 16"),
    ("get me some stone", "fetch rock 32; give rock 32 @me"),
    ("get enough wood for a chest", "get log 2"),
    ("get me enough planks for a boat", "fetch planks 5; give planks 5 @me"),
    ("get 20 sticks for me", "fetch stick 20; give stick 20 @me"),
    ("bring Alex some bread", "fetch bread 8; give bread 8 Alex"),
    ("get some sand and give it to Alex", "fetch sand 32; give sand 32 Alex"),
    ("get wood and bring it here", "fetch log 16; give log 16 @me"),
    ("get me wood and stone", "fetch log 16; fetch rock 32; give log 16 @me; give rock 32 @me"),
    // With mistakes.
    ("get me some wod", "fetch log 16; give log 16 @me"),
    ("get me soem wodd", "fetch log 16; give log 16 @me"),
    ("brng me coble", "fetch cobblestone 32; give cobblestone 32 @me"),
    ("i need a picaxe", "fetch stone_pickaxe 1; give stone_pickaxe 1 @me"),
    ("get me a swrod", "fetch stone_sword 1; give stone_sword 1 @me"),
    ("gte me daimonds", "fetch diamond 3; give diamond 3 @me"),
    ("plz get torchs", "get torch 16"),
    ("folow me", "follow @me"),
    ("cme here", "come @me"),
    // Where to be.
    ("come here", "come @me"),
    ("come to me", "come @me"),
    ("over here!", "come @me"),
    ("get over here", "come @me"),
    ("meet me here", "come @me"),
    ("meet me at the house", "goto @home"),
    ("go home", "goto @home"),
    ("come to Alex", "come Alex"),
    ("go to 100 -200", "goto 100 -200"),
    ("go to 100, 64, -200", "goto 100 64 -200"),
    ("meet me at 10 70 10", "goto 10 70 10"),
    ("follow me", "follow @me"),
    ("come with me", "follow @me"),
    ("follow Alex please", "follow Alex"),
    ("protect me", "guard @me"),
    ("watch my back", "guard @me"),
    ("help me!", "guard @me"),
    ("guard Alex", "guard Alex"),
    ("stop", "stop"),
    ("wait here", "stop"),
    ("stay there", "stop"),
    ("never mind", "stop"),
    ("stop following me", "stop"),
    ("this is home", "home"),
    ("remember this chest", "home"),
    ("remember this place", "home"),
    // Places with names.
    ("this is the village", "place add village"),
    ("this is our farm", "place add farm"),
    ("here is the old mine", "place add old mine"),
    ("remember this place as mine", "place add mine"),
    ("remember this spot as the lookout", "place add lookout"),
    ("call this place bobsville", "place add bobsville"),
    ("this is mine", "unknown I don't know that one. Say help to hear what I can do."),
    ("this is a nice day", "unknown I don't know that one. Say help to hear what I can do."),
    ("go to the village", "place go village"),
    ("guard the village", "guard place village"),
    ("go to old mine", "place go old mine"),
    ("come to the village", "place go village"),
    ("what places do you know?", "?places"),
    ("forget the village", "place forget village"),
    ("forget about the old mine", "place forget old mine"),
    ("forget it", "stop"),
    ("lead me to the village", "lead village @me"),
    ("take me to the village", "lead village @me"),
    ("show me the way to the old mine", "lead old mine @me"),
    ("lead me home", "lead @home @me"),
    ("take me home", "lead @home @me"),
    ("get some wood and lead me to the village", "get log 16; lead village @me"),
    // Jobs.
    ("go fishing", "fish"),
    ("catch 5 fish", "fish 5"),
    ("mine some iron", "mine iron 16"),
    ("chop some trees", "mine wood 16"),
    ("dig 20 sand", "mine sand 20"),
    ("keep getting wheat", "farm wheat"),
    ("go to sleep", "sleep"),
    ("go to bed", "sleep"),
    ("gear up", "gear iron"),
    ("make yourself diamond armor", "gear diamond"),
    ("give me your gear", "give gear 1 @me"),
    ("give me your sword", "give any_sword 1 @me"),
    ("give Alex your sword", "give any_sword 1 Alex"),
    ("give your iron pickaxe to Alex", "give iron_pickaxe 1 Alex"),
    ("give me your bread", "give bread 2304 @me"),
    ("give me 3 of your bread", "give bread 3 @me"),
    ("drop your stuff", "give all 1 @me"),
    ("drop everything", "give all 1 @me"),
    ("give Alex everything", "give all 1 Alex"),
    ("give me my stuff back", "return @me"),
    ("give me all your dirt", "give dirt 2304 @me"),
    ("empty your bag", "deposit"),
    ("put your stuff in the chest", "deposit"),
    ("grab some iron from the chest", "take iron_ingot 64"),
    ("harvest the crops", "harvest"),
    ("light up this area", "light"),
    ("go to the nether", "nether"),
    ("can you go to the nether please", "nether"),
    ("go back to the overworld", "overworld"),
    ("come back from the nether", "overworld"),
    ("go through the portal", "portal go"),
    ("build a portal", "portal"),
    ("build me a nether portal here", "portal"),
    ("make a nether portal", "portal"),
    ("defend the village", "raid"),
    ("can you help me fight off the raid", "raid"),
    ("fight off the raiders", "raid"),
    ("protect the village please", "raid"),
    ("start a raid", "raid start"),
    ("fight the wither", "boss wither"),
    ("help us kill the wither", "boss wither"),
    ("kill the ender dragon", "boss dragon"),
    ("lets go fight the dragon", "boss dragon"),
    ("attack the dragon with me", "boss dragon"),
    ("summon the wither", "boss wither summon"),
    ("light up the area around me please", "light"),
    ("can you light up the house", "light home"),
    ("light 20 blocks around here", "light 20"),
    ("light up everything within 10 blocks of home", "light 10 home"),
    ("light up the village", "place go village; light there"),
    ("put torches around the base", "light home"),
    ("place some torches", "light"),
    ("enchant your pickaxe", "enchant your pickaxe"),
    ("can you enchant my sword with fire aspect please", "enchant my sword with fire aspect"),
    ("enchant the diamond pickaxe with silk touch and come here", "enchant the diamond pickaxe with silk touch; come @me"),
    ("repair your armour", "repair your armor"),
    ("can you fix your diamond pickaxe please", "repair your diamond pickaxe"),
    ("repair your stuff and come here", "repair your stuff; come @me"),
    ("repair", "repair"),
    ("brew 3 healing potions", "brew 3 healing potions"),
    ("can you brew me some strong swiftness potions please", "brew some strong swiftness potions"),
    ("make me a fire resistance potion", "brew a fire resistance potion"),
    ("enchant", "unknown Enchant what? Say something like \"enchant your pickaxe with fortune\"."),
    // The chests at home.
    ("bring me 20 iron from the chests", "bring iron_ingot 20 @me"),
    ("get me some torches from the chest", "bring torch 16 @me"),
    ("bring Alex a stack of cobble from the chests", "bring cobblestone 64 Alex"),
    ("what's in the chests?", "stock"),
    ("what do we have at home", "stock"),
    ("tell me what's in the chests", "stock"),
    ("what have we got?", "stock"),
    ("how much iron do we have?", "stock iron_ingot"),
    ("how many torches are in the chests?", "stock torch"),
    ("do we have any diamonds", "stock diamond"),
    ("is there any coal in the chests?", "stock coal"),
    ("how much iron do you have", "?bag"),
    ("what do you have", "?bag"),
    ("put your loot away", "store"),
    ("settle down", "settle"),
    ("find a home please", "settle"),
    ("put your stuff in the chests please", "store"),
    ("check the chests", "chests"),
    ("check the chests and come back", "chests; come @me"),
    ("how much coal do we have and come here", "stock coal; come @me"),
    // Villagers.
    ("what do the villagers sell?", "trades"),
    ("who sells bread?", "trades bread"),
    ("who sells mending", "trades mending"),
    ("look at the villagers", "villagers"),
    ("trade with the villagers", "villagers"),
    ("buy 12 bread", "buy bread 12"),
    ("buy me some bread from the villagers", "buy bread 8; give bread 8 @me"),
    ("buy a mending book", "buy mending 1"),
    ("buy me a silk touch book", "buy silk_touch 1; give enchanted_book 1 @me"),
    ("sell all your wheat to the villagers", "sell wheat"),
    ("sell 40 wheat and come back", "sell wheat 40; come @me"),
    ("sell something", "ask Sell what?"),
    ("trade", "unknown Say what to trade: \"buy 6 bread\", or \"sell your wheat\"."),
    ("plant some carrots", "plant carrot 8"),
    ("come up to the surface", "surface"),
    ("fight me", "duel"),
    ("1v1 me to the death", "duel death"),
    ("how do i get an iron pickaxe?", "plan iron_pickaxe 1"),
    ("kill some cows", "get beef 8"),
    // Several in a row.
    ("get me some wood and meet me at the house", "fetch log 16; goto @home; give log 16 @me"),
    ("get me some wood and meet me here", "fetch log 16; give log 16 @me; come @me"),
    ("come here, then follow me", "come @me; follow @me"),
    ("mine 10 iron and then go home", "mine iron 10; goto @home"),
    ("get 8 torches, 4 bread and then sleep", "get torch 8; get bread 4; sleep"),
    // Questions and small talk.
    ("what are you doing?", "?doing"),
    ("wyd", "?doing"),
    ("how are you", "?how"),
    ("you ok?", "?how"),
    ("what's in your bag", "?bag"),
    ("why did you stop?", "?why"),
    ("why'd you stop", "?why"),
    ("where are you?", "?where"),
    ("where r u", "?where"),
    ("what can you do", "?help"),
    ("thanks!", "chat You're welcome."),
    ("good bot", "chat Thanks!"),
    ("hi", "chat Hi! Say help to hear what I can do."),
    // Unclear: one short question.
    ("go there", "ask Where to? Say coordinates, \"here\" or \"home\"."),
    ("follow him", "ask Follow who?"),
    ("get me some ore", "ask Which ore: iron, coal or copper?"),
    ("get me a tool", "ask Which tool: pickaxe, axe, shovel or sword?"),
    ("get some", "ask Get what?"),
    ("plant something", "ask Plant what: wheat, carrots, potatoes or beetroot?"),
    // Found by trying other sentences, after the parser was written.
    ("can you get me like 10 oak logs", "fetch oak_log 10; give oak_log 10 @me"),
    ("would you mind getting me some coal", "fetch coal 16; give coal 16 @me"),
    ("i wanna have a boat", "fetch oak_boat 1; give oak_boat 1 @me"),
    ("got any food?", "?bag"),
    ("do you have any wood", "?bag"),
    ("hand over the diamonds", "give diamond 2304 @me"),
    ("meet me at home with some wood", "fetch log 16; goto @home; give log 16 @me"),
    ("bring me wood at the house", "fetch log 16; goto @home; give log 16 @me"),
    ("catch me some fish", "fetch cod 5; give cod 5 @me"),
    ("lets go to bed", "sleep"),
    ("why are you just standing there", "?why"),
    ("are you stuck", "?why"),
    ("you there?", "chat Yes, I'm here."),
    ("smelt some iron", "get iron_ingot 8"),
    ("cook the beef", "get cooked_beef 8"),
    ("cook 5 chicken", "get cooked_chicken 5"),
    ("cook some potatoes", "get baked_potato 8"),
    ("gt 10 cobble then put it in the chest", "get cobblestone 10; deposit"),
    ("look after Alex", "guard Alex"),
    ("get me sum wood", "fetch log 16; give log 16 @me"),
    ("cna you brign me 16 cobblstone", "fetch cobblestone 16; give cobblestone 16 @me"),
    ("i need 20 torches quick", "fetch torch 20; give torch 20 @me"),
    ("what are you doing rn", "?doing"),
    ("go to x 40 z -20", "goto 40 -20"),
    ("go to x 40 y 64 z -20", "goto 40 64 -20"),
    ("chop down 3 trees", "mine wood 15"),
    ("cut down that tree", "mine wood 16"),
    ("look after me", "guard @me"),
    ("make a full set of iron tools", "gear iron"),
    ("give me half your bread", "unknown I can't work out half of something. Say how many, such as \"give me 10 bread\"."),
    ("hows your health", "?how"),
    ("im being attacked", "guard @me"),
    ("get me 1 stack of wood and give it to Alex", "fetch log 64; give log 64 Alex"),
    ("get wool for a bed", "get wool 3"),
    ("guard the house", "guard @home"),
    ("protect our base", "guard @home"),
    ("guard this place", "guard here"),
    ("guard 100 64 -200", "guard at 100 64 -200"),
    ("could you maybe get me a few stacks of wood", "fetch log 256; give log 256 @me"),
    ("i'd love some bread", "fetch bread 8; give bread 8 @me"),
    ("i could do with some torches", "fetch torch 16; give torch 16 @me"),
    ("wood please", "fetch log 16; give log 16 @me"),
    ("more wood", "fetch log 16; give log 16 @me"),
    ("walk with Alex", "follow Alex"),
    ("don't move", "stop"),
    ("how much wood do you have", "?bag"),
    ("gather some sugar cane", "get sugar_cane 8"),
    ("shear some sheep", "get wool 8"),
    ("this is our pen", "pen"),
    ("look after these animals", "pen"),
    ("forget the pen", "pen forget"),
    ("ride the horse", "ride horse"),
    ("ride a horse to the village", "ride horse village"),
    ("take the boat to 100 -200", "ride boat 100 -200"),
    ("get in the boat", "ride boat"),
    ("get in the boat with me", "ride boat"),
    ("hop on the horse and go home", "ride horse; goto @home"),
    ("go to the village by boat", "ride boat village"),
    ("go home by horse", "ride horse @home"),
    ("ride the minecart", "ride minecart"),
    ("ride the minecart to me", "ride minecart @me"),
    ("sail to the village", "ride boat village"),
    ("get off the horse", "ride off"),
    ("get out of the boat", "ride off"),
    ("get out of the cave", "surface"),
    ("ride the pig", "unknown I can ride a boat, a horse or a minecart. Say something like \"ride the horse to the village\"."),
    ("breed the animals", "breed"),
    ("can you breed some cows", "breed cow"),
    ("breed 3 pairs of pigs please", "breed pig 3"),
    ("breed the sheep in the pen", "breed sheep"),
    ("breed the wolves", "unknown I can breed cows, sheep, pigs, chickens and rabbits, one kind at a time."),
    ("tame a wolf", "tame wolf 1"),
    ("can you tame me two dogs please", "tame wolf 2"),
    ("go tame that horse", "tame horse"),
    ("tame the creeper", "unknown I can tame wolves, cats, parrots, horses, donkeys, mules and llamas, one kind at a time."),
    ("tell your pets to stay", "pets stay"),
    ("bring your pets along", "pets follow"),
    ("keep farming wheat until i say stop", "farm wheat"),
    ("mine some coal for me", "fetch coal 16; give coal 16 @me"),
    ("dig me some dirt", "fetch dirt 32; give dirt 32 @me"),
    ("get me full iron armor", "give gear 1 @me"),
    // More ways of saying it.
    ("could you pick up some seeds for me", "fetch wheat_seeds 8; give wheat_seeds 8 @me"),
    ("we need more torches", "fetch torch 16; give torch 16 @me"),
    ("can someone get me arrows", "fetch arrow 8; give arrow 8 @me"),
    ("feed me", "fetch cooked_meat 8; give cooked_meat 8 @me"),
    ("get me something to eat", "fetch cooked_meat 8; give cooked_meat 8 @me"),
    ("make us a boat please", "fetch oak_boat 1; give oak_boat 1 @me"),
    ("give me everything you have", "give all 1 @me"),
    // A question among other things waits for its turn.
    ("get 4 dirt and then tell me where you are", "get dirt 4; ask where"),
    ("tell me where you are", "?where"),
    ("what do you have and where are you?", "?bag"),
    ("bring me wood, then tell me what you have", "fetch log 16; give log 16 @me; ask bag"),
    ("bring me all your iron", "give iron_ingot 2304 @me"),
    ("dig down to diamonds", "mine diamond 16"),
    ("where'd you go", "?where"),
    ("you alive?", "?how"),
    ("what's your health", "?how"),
    ("i need a new sword", "fetch stone_sword 1; give stone_sword 1 @me"),
    ("we are out of food", "fetch cooked_meat 8; give cooked_meat 8 @me"),
    ("bring some bread home", "fetch bread 8; goto @home; give bread 8 @me"),
    ("put it all in the chest", "deposit"),
    ("get some rest", "sleep"),
    ("thanks buddy", "chat You're welcome."),
    ("good night", "chat See you."),
    ("what are you carrying", "?bag"),
    ("did you die", "?why"),
    ("where have you been", "?where"),
    ("farm some carrots for us", "farm carrot"),
    ("help me fight this creeper", "guard @me"),
    ("build me a house", "build house"),
    ("could you please build a wooden house over there", "build house wood"),
    ("make me a house", "build house"),
    ("make me a sword", "fetch stone_sword 1; give stone_sword 1 @me"),
    ("build a base", "build base"),
    ("build a wall", "build wall 10 3"),
    ("build a wall 20 long and 4 high out of oak planks", "build wall 20 4 oak_planks"),
    ("build me a tower 12 blocks high and 5 wide", "build tower 5 12"),
    ("build a tower, 7 wide, 9 high, and come here", "build tower 7 9; come @me"),
    ("build a 10x3 cobblestone wall", "build wall 10 3 cobblestone"),
    ("build a stone wall 8 by 2 at 10 64 -3", "build wall 8 2 cobblestone at 10 64 -3"),
    ("build a bridge five blocks long", "build bridge 5"),
    ("build me a chest", "get chest 1"),
    ("build the modern castle", "build modern castle"),
    ("build me something", "build"),
    // Not something we can do.
    ("teleport to Alex", "unknown I can't teleport. Say \"come here\" and I'll walk."),
    ("get me a unicorn", "unknown I don't know what \"unicorn\" is. Use its name in the game."),
    ("sing a song", "unknown I don't know that one. Say help to hear what I can do."),
];

fn planner() -> Arc<Planner> {
    Planner::shared(&[], Arc::new(Names::default()))
}

fn said(heard: &Heard) -> String {
    match heard {
        Heard::Do(orders) => orders.iter().map(|o| o.join(" ")).collect::<Vec<_>>().join("; "),
        Heard::Ask(question) => format!("?{}", format!("{question:?}").to_lowercase()),
        Heard::Chat(reply) => format!("chat {reply}"),
        Heard::Unclear(doubt) => format!("ask {}", doubt.question),
        Heard::Unknown(hint) => format!("unknown {hint}"),
    }
}

fn places() -> Vec<String> {
    vec!["village".into(), "old mine".into()]
}

fn hear(text: &str) -> String {
    let planner = planner();
    let item = |words: &str| planner.token_for(words);
    let players = ["Alex".to_owned(), "Steve Two".to_owned()];
    said(&understand(text, &Ears { item: &item, players: &players, places: &places() }))
}

fn answer_to(first: &str, then: &str) -> Option<String> {
    let planner = planner();
    let item = |words: &str| planner.token_for(words);
    let players = ["Alex".to_owned()];
    let ears = Ears { item: &item, players: &players, places: &places() };
    let Heard::Unclear(doubt) = understand(first, &ears) else { panic!("{first:?} is clear") };
    answer(&doubt, then, &ears).map(|h| said(&h))
}

#[test]
fn every_sentence_becomes_what_was_meant() {
    assert!(SENTENCES.len() >= 80);
    let wrong: Vec<String> =
        SENTENCES.iter().filter(|(text, want)| hear(text) != *want).map(|(text, want)| format!("{text:?}: {:?}, not {want:?}", hear(text))).collect();
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), SENTENCES.len(), wrong.join("\n"));
}

#[test]
fn an_answer_finishes_the_question() {
    let reads = |first: &str, then: &str, want: &str| assert_eq!(answer_to(first, then).as_deref(), Some(want), "{first:?} {then:?}");
    reads("get me some ore", "coal", "fetch coal 16; give coal 16 @me");
    reads("get me some ore", "iron please", "fetch raw_iron 8; give raw_iron 8 @me");
    reads("get me some ore", "yes", "fetch raw_iron 8; give raw_iron 8 @me");
    reads("get me a tool", "axe", "fetch stone_axe 1; give stone_axe 1 @me");
    reads("go there", "home", "goto @home");
    reads("go there", "here", "come @me");
    reads("go there", "10 64 -3", "goto 10 64 -3");
    reads("follow him", "Alex", "follow Alex");
    reads("get some", "wood", "get log 16");
    reads("plant something", "potatoes", "plant potato 8");
    reads("come here and get me some ore", "copper", "come @me; fetch raw_copper 8; give raw_copper 8 @me");
    reads("follow him", "nvm", "chat Okay.");
    assert_eq!(answer_to("follow him", "lol what"), None, "not an answer");
}

#[test]
fn an_offer_is_taken_or_turned_down() {
    let planner = planner();
    let item = |words: &str| planner.token_for(words);
    let ears = Ears { item: &item, players: &[], places: &[] };
    let give: Order = ["give", "bread", "8", "Alex"].map(String::from).to_vec();
    let offer = Doubt::offer("Want some food?", give.clone());
    for yes in ["yes", "yes please", "sure", "ok", "please"] {
        assert_eq!(answer(&offer, yes, &ears), Some(Heard::Do(vec![give.clone()])), "{yes}");
    }
    assert_eq!(answer(&offer, "no thanks", &ears), Some(Heard::Chat("Okay.")));
    assert_eq!(answer(&offer, "get me some wood", &ears), None, "something else altogether");
}

#[test]
fn knows_who_is_spoken_to() {
    let me = ["Rex".to_owned(), "Rex123".to_owned()];
    let others = ["Alex".to_owned(), "Bob".to_owned()];
    let reads = |text: &str, prefix: &str, want: Address, rest: &str| {
        assert_eq!(address(text, prefix, &me, &others, false), (want, rest.to_owned()), "{text:?}");
    };
    // Another bot's answer isn't an order to us.
    assert_eq!(address("Coming, Rex!", "#", &me, &others, true), (Address::NotAtAll, "Coming, Rex!".to_owned()));
    assert_eq!(address("Rex, come here", "#", &me, &others, true), (Address::Me, "come here".to_owned()));
    reads("Rex, get me wood", "#", Address::Me, "get me wood");
    reads("hey rex can you come here", "#", Address::Me, "can you come here");
    reads("get me wood, Rex", "#", Address::Me, "get me wood");
    reads("come here rex!", "#", Address::Me, "come here");
    reads("#Rex come", "#", Address::Me, "come");
    reads("!rex come", "#", Address::Me, "come");
    reads("@rex123 stop", "#", Address::Me, "stop");
    reads("#get me wood", "#", Address::Nobody, "get me wood");
    reads("bots, come here", "#", Address::Everyone, "come here");
    reads("everyone stop", "#", Address::Everyone, "stop");
    reads("Alex, come here", "#", Address::Other, "");
    reads("#Alex get wood", "#", Address::Other, "");
    reads("come here Bob", "#", Address::Other, "");
    reads("protect Rex", "#", Address::NotAtAll, "protect Rex");
    reads("follow Alex", "#", Address::NotAtAll, "follow Alex");
    reads("folow Alex", "#", Address::NotAtAll, "folow Alex");
    reads("look after Alex", "#", Address::NotAtAll, "look after Alex");
    reads("give it to rex", "#", Address::NotAtAll, "give it to rex");
    reads("i need wood", "#", Address::NotAtAll, "i need wood");
    reads("!come", "#", Address::NotAtAll, "!come");
}

#[test]
fn exact_commands_are_told_from_sentences() {
    let planner = planner();
    let item = |words: &str| planner.token_for(words);
    let players = ["Alex".to_owned()];
    let ears = Ears { item: &item, players: &players, places: &places() };
    let is = |text: &str| {
        let words: Vec<&str> = text.split_whitespace().collect();
        is_exact(words[0], &words[1..], &ears)
    };
    for text in [
        "come",
        "stop",
        "get log 5",
        "get oak log",
        "give gear",
        "give dirt 3 Alex",
        "goto ~5 ~0",
        "follow",
        "follow Alex",
        "mine iron 20",
        "fish 3",
        "say hello there",
        "home new",
        "duel Alex death",
        "place",
        "place add old farm",
        "place go village",
        "lead village",
        "lead the old mine Alex",
        "lead home",
        "light",
        "light 24 home",
        "nether",
        "portal at ~5 64 ~",
        "raid",
        "raid start",
        "boss dragon anyway",
        "boss wither summon at 100 64 -200",
        "light 8 at ~ ~ ~5",
        "ride boat",
        "ride horse 100 -200",
        "ride minecart village",
        "ride off",
    ] {
        assert!(is(text), "{text}");
    }
    for text in [
        "come here please",
        "get me some wood",
        "get wood and meet me here",
        "stop following me",
        "follow me",
        "give me wood",
        "help me",
        "go home",
        "fish for a while",
    ] {
        assert!(!is(text), "{text}");
    }
}

#[test]
fn nothing_said_in_chat_can_break_it() {
    let long = "get wood and ".repeat(400);
    let odd = [
        "",
        " ",
        ",,,,,and and then then",
        "get 999999999999999999999 wood",
        "get -5 wood",
        "get 0 wood",
        "go to 1e99 NaN",
        "get me §cred§r wood",
        "💀💀💀 get ☃ wood",
        "get me wood; say /op me",
        "/kill @e",
        "get_me_wood",
        "a a a a a a a a a a a a a a a a a a",
        "enough for a",
        "enough",
        "come come come come come come",
        "\u{0}\u{1}\u{202e}",
        long.as_str(),
    ];
    for text in odd {
        let got = hear(text);
        assert!(got.len() < 400, "{text:?} -> {got}");
        for order in got.split("; ") {
            assert!(!order.starts_with("say ") && !order.starts_with("move "), "{text:?} -> {got}");
        }
    }
    // Every mix of words the parser knows and junk must come out as something, and fast.
    let words = [
        "get", "me", "wood", "and", "then", "to", "the", "chest", "come", "here", "12", "stack", "of", "my", "for", "a", "give", "it", "home",
        "Alex", "go", "what", "why", ",", "?", "!", "zzz",
    ];
    let mut seed = 7_u64;
    for _ in 0..3000 {
        let text: Vec<&str> = (0..seed % 9 + 1)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                words[(seed >> 33) as usize % words.len()]
            })
            .collect();
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        hear(&text.join(" "));
    }
}
