package {
    import flash.display.*;
    import flash.events.*;
    import flash.net.URLRequest;
    import flash.utils.Dictionary;

    public class ReplaceViews extends MovieClip {
        private var bus:EventDispatcher = new EventDispatcher();
        private var table:Dictionary = new Dictionary();
        private var stranger:Sprite = new Sprite();
        private var hall:Loader = new Loader();
        private var bag:Loader = new Loader();
        private var client:Sprite = new Sprite();
        private var step:int = 0;
        private var delay:int = 0;

        public function ReplaceViews() {
            addEventListener(Event.ENTER_FRAME, advance);
        }
        private function advance(e:Event):void {
            if (delay-- > 0) return;
            if (step == 0) {
                stage.addChild(client);
                client.addChild(hall);
                client.addChild(new Sprite());
                client.addChild(new Sprite());
                client.addChild(bag);
                bus.addEventListener("doTask550", other);
                table[stranger] = true;
            }
            if (step == 0 || step == 2) {
                hall.load(new URLRequest("Map_10015.swf"));
                bag.load(new URLRequest("BagViewPanel.swf"));
                step++;
                return;
            }
            if (step == 1 || step == 3) {
                if (!hall.content || !bag.content) return;
                Object(hall.content).listen(bus);
                // A preview sprite allocated by the host, as in the shared avatar UI.
                Object(bag.content).bind(table, new Sprite());
                if (step == 1) {
                    step = 5;
                } else {
                    step = 4;
                }
                delay = 3;
                return;
            }
            if (step == 5) {
                Object(bag.content).removeChild(Object(bag.content).preview);
                hall.unload();
                bag.unload();
                step = 2;
                delay = 3;
                return;
            }
            if (step == 4) {
                removeEventListener(Event.ENTER_FRAME, advance);
                var total:int = 0;
                for (var k:Object in table) total++;
                trace("keys=" + total + " other=" + table[stranger] +
                      " current=" + (table[Object(bag.content).preview] == bag.content));
                bus.dispatchEvent(new Event("identyCredit"));
                bus.dispatchEvent(new Event("doTask550"));
            }
        }
        private function other(e:Event):void { trace("other"); }
    }
}
