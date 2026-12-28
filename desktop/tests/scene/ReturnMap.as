package {
    import flash.display.MovieClip;
    import flash.events.Event;
    import flash.net.URLRequest;

    public class ReturnMap extends MovieClip {
        private var loader:GameLoader = new GameLoader();
        private var events:int;
        public function ReturnMap() {
            addChild(loader);
            loader.contentLoaderInfo.addEventListener(Event.UNLOAD, restoreMap);
            loader.contentLoaderInfo.addEventListener(Event.COMPLETE, exitGame);
            loader.load(new URLRequest("Scene.swf"));
        }
        private function restoreMap(e:Event):void {
            events++;
            if (loader.content == null || loader.content.width != 32) trace("late");
            // 一个监听器再次请求卸载，不得重复派发事件。
            if (events < 3) loader.unloadAndStop(false);
        }
        private function exitGame(e:Event):void {
            loader.unload();
            loader.unloadAndStop(false);
            trace("calls=" + loader.calls + " events=" + events + " children=" + loader.numChildren);
        }
    }
}
import flash.display.Loader;
class GameLoader extends Loader {
    public var calls:int;
    public function GameLoader() { super(); }
    override public function unload():void {
        // 旧引擎会递归调用这里，限制深度以免测试进程崩溃。
        if (++calls <= 5) super.unloadAndStop(false);
    }
}
