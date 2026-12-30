package {
    import flash.display.*;
    import flash.events.*;
    import flash.net.URLRequest;
    import flash.utils.Dictionary;

    public class DelayedBag extends MovieClip {
        private var table:Dictionary = new Dictionary();
        private var outsider:Sprite = new Sprite();
        private var moved:Sprite;
        private var shared:Sprite = new Sprite();
        private var client:Sprite = new Sprite();
        private var map:Loader = new Loader();
        private var bag:Loader = new Loader();
        private var previews:Array;
        private var external:Boolean;
        private var loaded:Boolean;
        private var rounds:int;
        private var phase:int;
        private var round:int;
        private var wait:int;

        public function DelayedBag() {
            external = loaderInfo.parameters.previews == "local";
            loaded = external || loaderInfo.parameters.previews == "yes";
            rounds = int(loaderInfo.parameters.rounds);
            if (rounds < 1) rounds = 20;
            addEventListener(Event.ENTER_FRAME, advance);
        }

        private function callback():String { return "moved"; }

        private function advance(e:Event):void {
            if (wait-- > 0) return;
            if (phase == 0) {
                stage.addChild(client);
                client.addChild(map);
                client.addChild(shared);
                client.addChild(new Sprite());
                client.addChild(bag);
                map.load(new URLRequest("Map_10015.swf"));
                phase = 1;
            }
            if (phase == 1) {
                bag.load(new URLRequest("BagViewPanel.swf"));
                phase = 2;
                return;
            }
            if (!bag.content || !map.content) return;
            var panel:MovieClip = MovieClip(bag.content);
            var sprite:Sprite;
            if (phase == 2) {
                table[panel] = true;
                table[outsider] = "outside";
                if (round == 0) {
                    moved = new Sprite();
                    panel.addChild(moved);
                    table[moved] = callback;
                }
                previews = [];
                for (var i:int = 0; i < 4; ++i) {
                    sprite = new Sprite();
                    table[sprite] = panel;
                    if (loaded) {
                        var sub:Loader = new Loader();
                        sprite.addChild(sub);
                        sub.load(new URLRequest(external ? "preview" + i + ".swf" : "Scene.swf"));
                    }
                    previews.push(sprite);
                }
                delete table[panel];
                phase = 3;
                wait = 2;
                return;
            }
            if (phase == 3) {
                for each (sprite in previews) panel.addChild(sprite);
                phase = 4;
                wait = 2;
                return;
            }
            if (loaded) {
                for each (sprite in previews) {
                    var child:DisplayObject = Loader(sprite.getChildAt(0)).content;
                    if (!child) return;
                    if (!external && (child.width != 32 || MovieClip(child).totalFrames != 2)) {
                        trace("bad preview");
                        return;
                    }
                }
            }
            var count:int;
            for (var key:Object in table) count++;
            var valid:Boolean = table[outsider] === "outside" && table[moved] is Function && table[moved]() === "moved";
            for each (sprite in previews) valid = valid && table[sprite] === panel;
            trace(++round + " " + count + " " + valid);
            if (round == rounds) {
                removeEventListener(Event.ENTER_FRAME, advance);
                return;
            }
            if (round == 1) shared.addChild(moved);
            for each (sprite in previews) panel.removeChild(sprite);
            previews = null;
            bag.unload();
            wait = 2;
            phase = 1;
        }
    }
}
